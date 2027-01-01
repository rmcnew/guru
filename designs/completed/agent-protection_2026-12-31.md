# Design: Agent Protection

- **Status:** phases P1–P4 and P6 of the
  [plan](../plans/agent-protection_2026-12-31.md) are built. P5, which offers a local
  project's devcontainer, is not; phases P2 and P3 of the
  [devcontainer-detection plan](../plans/feature-devcontainer-detection_2026-12-26.md), which
  it builds on, are.
- **What this part is:** the settled design, including the corrections made after the code
  review of 2026-12-31. The plan holds the reasoning, the test plan, and the traceability. The
  design review of the plan's first draft follows this part, as it was written.
- **Where it goes:** under the plan's Q7, this document moves to `designs/completed/` once P5
  is built.

## D42: where agents run

Design D24 ([initial design](completed/initial_design_2026-12-13.md) §16.2) stays: an agent
runs in the project's environment, with the tab page's working directory as the project root.
D42 adds that this environment is a devcontainer or an SSH host. It is never the machine guru
runs on, and never a place from which the agent can reach this machine's files, its
credentials, or guru's own connections. No configuration key, project file, command-line
option, environment variable, `:` command, Cargo feature, or test hook turns the rule off.

## Enforcement

| # | Where | Check |
|---|-------|-------|
| E1 | `Editor::agent_new` | `AgentHost::try_from` refuses a local working directory before anything is created |
| E2 | Types | `AgentHost` cannot hold `EnvId::Local`; `StartRequest.env` and `ShellOrigin::AgentSignIn` carry it |
| E3 | `env::AgentEnvs::resolve` | Never returns the local environment |
| E4 | The session's start task | `placement::assess` on the host's facts |
| E5 | `acp::run_agent`, before the spawn | The environment is not local |
| E6 | Agents' terminals and file reads | Go through `AgentEnvs` |
| E7 | `core::event::check_shell_job` | An agent's sign-in runs only where the agent runs. It is checked by the dispatcher, by `event_loop::carry_out` before the terminal is released, by `jobs::run_with_terminal`, and by `jobs::run_captured` |
| E8 | `tests/layering.rs` | `src/acp/` names no route to the local environment. This is a tripwire, not the enforcement |
| E9 | `env/ssh.rs` | Every `ssh` that guru runs clears forwarding. Control-socket names hash the tag `guru-ssh-2`, so a master started without these options is never reused |
| E10 | `env/container.rs` | Every command after `inspect` names the container by the `Id` that was inspected |

E3, E5, and E7 are contracts that also hold in release builds. Each repeats its check in its
body, logs a violation with `core::violation::report`, and fails the start or the job.

## The host check

`Environment::agent_host_facts` reports what an environment is. Its default implementation
fails, so an environment type that has not implemented it can never hold an agent. `LocalEnv`
reports `HostFacts::Local`, which is always refused. `EnvHandle` checks that the facts are of
the environment's own kind.

The facts are gathered in the session's start task (`Phase::Checking`), which `:Agent stop`
cancels. They are kept for the connection, and only when the check succeeds.
`placement::assess(facts, local dirs, acknowledgement)` returns `Allowed`, `Ask(findings)`,
or `Refused`. A refusing finding always wins and cannot be acknowledged. Asking findings
need an acknowledgement for the same container id.

**Paths on this machine.** `env::hostpath::resolve_near` resolves every path the check
compares: guru's directories, the home directory, the sockets, the project folder, and each
mount's source. It works one component at a time, as the kernel does when it opens a path.
Each symbolic link is replaced by where it leads, even when the target does not exist yet,
and components that do not exist are appended as they are. A loop of links, a component that
cannot be inspected, or a relative path leaves the path only normalized, and the mount then
gets an `Unresolved` finding.

**Containers.** Only devcontainers can hold an agent: containers that carry the Dev Containers
CLI's labels. The facts are the inspected `Id` (64 hex digits), `HostConfig`, and every
declared mount, including the ones that `verify_mounts` drops. A named volume counts as a
mount when it is a volume of the `local` driver and either of these holds:

- it binds a host path: `bind` or `rbind` appears in its `type` option, as Podman writes it,
  or in its `o` option, as Docker does;
- it mounts a disk device or an image file of this machine: `device` is a path here.

A `tmpfs` volume, and one kept in the engine's own storage, do not count. A `local` volume of
a network share makes the check fail (`EngineProblem::VolumeShare`), because the share may be
served from this machine. Volumes of other drivers count as the engine's own storage.

The project folder is the one that `devcontainer.local_folder` names. It counts only if the
container bind-mounts exactly that folder and it does not hold the home directory or any of
guru's directories. The findings come in two tiers:

| Tier | Findings |
|------|----------|
| Refuse | A mount of `/`, of the home directory, or of a directory that holds it (`RootOrHome` says which). A mount that overlaps one of guru's directories, in either direction. A mount that overlaps, in either direction, a socket that starts programs here or a directory of such sockets: engine sockets, the session bus, `/run/user/{euid}/systemd`, and the paths in `DOCKER_HOST` and `CONTAINER_HOST` |
| Ask | Privileged mode; the host's process, network, or IPC namespace; relaxed confinement; host devices; added capabilities; a mount that overlaps `~/.ssh` or `$SSH_AUTH_SOCK`; a mounted socket; an unresolved source; host files outside the project folder |

**SSH hosts.** Before the first agent on a connection, guru writes a new random token to a
private file (0600, made with `O_EXCL` and `O_NOFOLLOW`) in each of four directories: the
control directory, the home directory, the state directory, and the configuration directory.
It then asks the host to read the same paths, which it passes as positional parameters, with
a 15-second timeout. A match in the control directory means the host is this machine
(`SameMachine`); a match in any of the others means a shared directory (`SharedDirectory`).
Both are refused, and so is a host where the check cannot run (`Unchecked`). Probe files that
a stopped guru left behind are removed at startup once they are an hour old. That cleanup
lists, inspects, and removes them only through the directory it opened, never by its path
again.

**The question.** For asking findings, guru asks `[R]efuse, (S)tart anyway`. It lists up to
eight findings, fewer on a short screen, and the transcript lists them all. "Start anyway" is
remembered for that container's id until guru exits.

## Files on both sides of a bind mount

`EnvInfo` carries the verified bind mounts (`MountMap`) and every mount point.
`EnvInfo::local_path` maps a container path through the longest mount that covers it, and
refuses when a deeper mount point lies between them. `container_path` is its inverse.

- Unsaved changes in the file's local buffer count as the user's in three places: the check
  before a prompt is sent, an agent's write (the Keep question), and a reject (the
  RestoreChanged question).
- Every read local buffer of the file takes the text that each agent save writes, or that a
  reject restores, as one undo step. If the buffer had changes of the user's, this happens
  only once the user chooses the agent's version. While the save waits, or after it fails
  while the buffer still holds that text, the text is the agent's, so the agent's next write
  asks nothing. The file watcher ignores the buffer until the last queued save of the file is
  done. The buffer then takes that save's fingerprint, and it is marked saved if it holds the
  file's text. Edits made in the meantime stay the user's.
- When an agent's command ends, guru checks the local buffers of files in the container's
  mounts as well as the container's own buffers.
- When a rejected turn deletes a file it created, or drops one it never saved, the file's
  local buffer goes too.
- A read of a file that no container buffer holds is served from the local buffer.
  `:Agent add` on a local buffer sends the container path; a file the agent cannot reach goes
  as text, with its name.

## Decisions

D1–D12 are settled as the plan's §11 proposes them, and Q1–Q9 as it recommends:

- D1: the local environment is refused even when guru itself runs in a container.
- D2: there is no bypass for tests; tests use a fake container engine.
- D3: only devcontainers count as containers for agents.
- D4: forwarding is cleared on every `ssh` that guru runs.
- D5: SSH hosts are checked with token probes, and the check fails closed.
- D6: container findings come in two tiers, and answers are remembered by container id.
- D7: the host-facts method fails closed by default.
- D8: P5 offers a devcontainer and never starts one silently.
- D9: P6 maps verified mounts.
- D10: D42 is added to D24.
- D11: containers are named by their inspected id.
- D12: control-socket names are salted.

## Accepted risks

These are the risks of the plan's §6.2:

- the user's own answers to the questions;
- the engine and `ssh` programs that the user configured;
- the network reachable from the chosen host;
- directories that the host sees under another path;
- labels set by anyone who has the engine;
- the limits of the scanner;
- container escapes;
- credentials kept inside the devcontainer.

Two more follow from the design as built:

- **Volumes of other drivers.** Their storage counts as the engine's own, so a plugin that
  binds host directories is not seen.
- **Local buffers opened under another name.** A local buffer opened through a symbolic link
  to the mounted folder is not matched with the container's buffer. The file watcher's W12
  question still asks before it is overwritten.

## Corrections after the code review of 2026-12-31

| Finding | Correction | Regression tests |
|---------|------------|------------------|
| H-1 | `resolve_near` follows dangling links to their targets | `env/hostpath.rs::resolve_near_follows_a_dangling_link_to_where_it_leads`, `::resolve_near_follows_a_chain_of_dangling_relative_links`, `::resolve_near_refuses_a_loop_behind_a_dangling_link_and_relative_paths`; `env/container.rs::a_dangling_link_in_the_project_and_a_podman_bind_volume_are_refused` |
| H-2 | Host-control and SSH-agent paths are compared in both directions | `placement/tests.rs::engine_sockets_the_session_bus_and_user_systemd_are_refused` (now with `systemd/private`) |
| H-3 | Volumes: `type=bind`, devices and image files, network shares | `env/container.rs::podman_s_bind_volumes_without_o_count_as_bind_mounts`, `::a_volume_of_a_device_or_image_here_counts_as_a_mount_of_it`, `::a_volume_of_a_network_share_fails_the_check` |
| M-1 | Every read local buffer follows; the agent owns the text while a save waits or after it fails; mounts are checked when a command ends; deletions take the local buffer | `core/editor/agent_tests.rs::an_unchanged_local_buffer_takes_the_agent_s_write_and_raises_no_w11`, `::a_second_write_while_the_first_is_saved_asks_nothing_of_the_local_buffer`, `::reads_after_a_write_through_a_mount_get_the_agent_s_text_from_the_local_buffer`, `::a_command_that_ends_checks_local_buffers_in_the_container_s_mount`, `::deleting_a_created_file_takes_its_local_buffer_too`, `::dropping_a_created_file_that_was_never_saved_takes_its_local_buffer_too`, and `::a_failed_save_through_a_mount_leaves_the_local_buffer_changed` (extended) |
| L-1 | Probe cleanup works through the opened directory; `run_captured` checks the job | `env/probe.rs::stale_probes_are_removed_from_the_directory_opened_even_if_its_path_moves`; `app/jobs.rs::run_captured_refuses_a_local_agent_sign_in` |
| L-2 | `RootOrHome` names what is mounted; the Keep question names both buffers and says that `u` brings changes back | `placement/tests.rs::a_directory_above_home_is_not_called_the_home_directory`; `agent_tests.rs::a_write_asks_once_naming_both_buffers_when_both_have_changes` |
| L-3 | This record. The crate's version stays at 0.1.2 until the release that ships non-local agents, which is the maintainer's to cut | — |

---

# Design Review: Agent Protection Plan (`plans/agent-protection_2026-12-31.md`)

- **Plan Reviewed:** [agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) (commit `95111b440df5cd5033dfffa3faa8707409b8ab68f36707108d65b6c23120bb4e` on branch `agent-protection`)
- **Review Date:** 2026-12-31
- **Reference Specifications:**
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md) (§4.2–§4.7, §7.6, §8.5, §10, §16, §17.1, §21, D12–D14, D24, D34, D39)
  - [security_review_2026-12-25.md](file:///workspaces/guru/designs/completed/security_review_2026-12-25.md) (§1–§7, G19–G29)
  - [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md)

---

## 1. Executive Summary

[agent-protection_2026-12-31.md](file:///workspaces/guru/plans/agent-protection_2026-12-31.md) proposes a well-structured, defense-in-depth architecture to ensure AI agents—and every child command or terminal sign-in they trigger—execute only inside a devcontainer or on a remote SSH host, never in the local environment:

- **Sound core architecture:** Encoding the invariant in `core::agent::placement::AgentHost` (excluding `EnvId::Local` by construction), isolating the ACP service behind `acp::AgentEnvs`, separating pure policy (`placement::assess`) from effectful fact gathering (`Environment::agent_host_facts` with a fail-closed trait default), clearing SSH forwardings on `ssh` invocations, and disallowing any configuration or `test-util` bypass fit guru's pure-core / message-passing / Design-by-Contract principles ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §6–§13).
- **Clear incremental phasing:** Splitting enforcement (`P1`), devcontainer label recognition (`P2`), SSH hardening and directory probes (`P3`), container isolation findings (`P4`), local-to-devcontainer handoff (`P5`), and cross-mount buffer safety (`P6`) keeps each PR reviewable and independently verifiable.

Checking every enforcement point, state transition, path comparison, and error path in the plan against the current implementation uncovered **6 High**, **6 Medium**, and **3 Low** issues that should be addressed in the plan before implementation begins:

| # | Severity | Category | Summary |
|---|----------|----------|---------|
| [H-1](#h-1-e7-guards-dispatcherdispatch-instead-of-the-live-terminal-sign-in-path-in-event_loopcarry_out-and-terminalscreenhand_over) | High | Security / Architecture | **E7 guards the wrong execution path:** `start_agent_shell` emits `ShellMode::Terminal`, which [event_loop.rs](file:///workspaces/guru/src/app/event_loop.rs#L235) sends directly to `TerminalScreen::hand_over` → `run_with_terminal`, never reaching [dispatch.rs](file:///workspaces/guru/src/app/dispatch.rs#L976). |
| [H-2](#h-2-verify_mounts-strips-single-file-socket-mounts-and-unverified-mounts-from-inspectedmounts-blinding-container-findings) | High | Security | **`verify_mounts` erases socket and rootful mounts:** [container.rs](file:///workspaces/guru/src/env/container.rs#L318) removes every single-file/socket mount (`OFlags::DIRECTORY` fails on `podman.sock` / `docker.sock` / `$SSH_AUTH_SOCK`) and clears all mounts when `/proc/{pid}` is unverified, blinding `agent_host_facts` if it reuses `Inspected.mounts`. |
| [H-3](#h-3-container-mount-path-checks-miss-descendant-guru-mounts-non-existent-localdirs-symlinks-spoofed-local_folder-roots-and-systemd-user-sockets) | High | Security | **Container mount path gaps:** `MountsGuruDir` only checks mounts containing a guru directory (missing file/subdir mounts *inside* one, such as `config.toml` or an SSH control socket); non-existent `LocalDirs` cannot use `std::fs::canonicalize` directly; a spoofed `devcontainer.local_folder` of `$HOME` or `/` hides `~/.ssh` from `HostFiles`; and host user-systemd/D-Bus sockets (`/run/user/{uid}/bus`, `systemd`) are omitted. |
| [H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou) | High | Security / TOCTOU | **Connection-reuse & container-swap bypasses:** `SshEnv::open` attaches via `Session::resume_mux` to any existing `c-{hash}` master (which may have been started without E9's forwarding flags), and `ContainerEnv::exec_prefix` invokes `<engine> exec` by mutable container *name* rather than the inspected container `Id`. |
| [H-5](#h-5-hostquestion-deadlocks-managerstart-risks-blocking-the-acp-manager-loop-and-survives-agent-stop-in-drop_agent_questions) | High | Error Handling / State Machine | **`HostQuestion` lifecycle bugs:** `Manager::start` leaves `Agent.phase` in `Phase::Spawning`, causing the re-sent `Start` after "Start anyway" to be rejected as `"the agent is already running"`; awaiting `agent_host_facts` inline in `Manager::start` blocks all ACP sessions; and `drop_agent_questions` fails to remove or close `Question::Host` on `:Agent stop`. |
| [H-6](#h-6-startrequestacknowledged-omits-container_id-allowing-acknowledgements-to-carry-over-to-a-recreated-container-with-the-same-name) | High | Security | **Acknowledgement replay across recreated containers:** `StartRequest.acknowledged: Vec<Finding>` and `placement::assess` omit `container_id`, so `:Agent restart` or a second session in a recreated `container://name` silently reuses acknowledgements granted to the old container ID, violating §4.5. |
| [M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers) | Medium | Security / Error Handling | **SSH probe robustness & coverage:** `$HOME` is not probed (missing shared NFS homes when `~/.config/guru` does not exist or XDG dirs are local); `SshEnv::spawn_process` has no timeout on hung shells/NFS; trailing newlines in probe files break line counts; and `O_EXCL \| O_NOFOLLOW` probe helpers do not yet exist in `paths.rs` / `store.rs`. |
| [M-2](#m-2-p6-bind-mount-synchronization-leaves-local-buffers-dirty-after-questionkeep-skips-local-edits-on-agent-reject-and-ignores-shadowed-sub-mounts) | Medium | Data Integrity / Error Handling | **P6 cross-mount data hazards:** Choosing "Agent's" on `Question::Keep` leaves the local buffer `is_modified()`, causing a second W12 prompt instead of auto-reloading; `:Agent reject` overwrites unsaved post-turn edits in the local buffer without `Question::RestoreChanged`; `:Agent add` sends unusable host paths; and shadowed sub-mounts inside a verified workspace mount are not excluded. |
| [M-3](#m-3-opening-containerfake-from-the-command-line-leaves-current_dir-local-breaking-agent-new-and-p1s-planned-pty-tests) | Medium | Design / Testing | **Remote buffer vs. local working directory:** `guru container://fake/…` leaves `Editor::current_dir()` set to the local startup directory ([app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L319)), so `:Agent new` fails E1 unless `:tcd` / `:Container attach` sets a remote working directory—breaking P1's planned `tests/pty.rs` setup as written. |
| [M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent) | Medium | Error Handling / Contracts | **Contract & error-type mismatches:** `PlacementError::Local` carries a working directory that neither `TryFrom<EnvId>` nor `assess` has; `EnvHandle::agent_host_facts` lacks its promised §5.12 contract and `conformance.rs` coverage; `AgentEnvs::resolve`'s early `return None` suppresses its own `#[ensures]` in debug builds; and `run_agent` is a private `async fn`. |
| [M-5](#m-5-testslayeringrss-path-scanner-cannot-detect-single-ident-types-wildcard-imports-or-enviddefault-for-e8) | Medium | Testing / Layering | **E8 scanner limitations:** [tests/layering.rs](file:///workspaces/guru/tests/layering.rs#L257) drops 1-segment identifiers, ignores `*` in `use` trees, matches prefixes only, misses `EnvId::default()` (which returns `EnvId::Local`), and scans `src/acp/tests.rs` too. |
| [M-6](#m-6-p5-devcontainer-offer-needs-agent-name-validation-first-the-r12-idle-input-gate-busy-queue-cleanup-and-direct-invocation) | Medium | UX / Error Handling | **P5 async handoff edge cases:** `agent_new` must validate `[agents.<name>]` before `Effect::FindDevcontainer`; the async offer must wait for the R12 Normal-mode idle gate; file-service busy errors must clear `Pending::Agent`; and chaining must call `agent_new(Some(&name))` directly instead of `run_ex`. |
| [L-1](#l-1-docker-and-podman-inspect-variations-null-arrays-colon-delimited-securityopt-podman-unmasksystempaths-and-ns-modes) | Low | Compatibility / Security | **Engine `inspect` dialects:** Handle JSON `null` arrays in `HostConfig`, `seccomp:unconfined` / `apparmor:unconfined`, Podman's `systempaths=unconfined` / `unmask=*`, and `ns:/...` namespace modes. |
| [L-2](#l-2-multi-line-findings-scroll-headers-off-draw_prompt-and-render-j-in-single-line-editorerror) | Low | UI / Error Formatting | **Prompt & status-bar truncation:** `draw_prompt` clips tall prompts from the top (hiding `Privileged` behind 25+ `HostFiles` lines on 24-row terminals), and `StartFailed` passes multi-line text to single-line `Editor::error` (rendering `\n` as `^J`). |
| [L-3](#l-3-document-trust-in-the-configured-local-container-engine-and-ssh-binaries-in-62) | Low | Security Documentation | **Threat-model clarity:** Record in §6.2 that guru trusts the user's configured `[container] engine` and local `ssh` binaries (explaining why P1's fake-engine test strategy does not contradict R4). |

---

## 2. Design Goals & Requirements Evaluation

| Goal / Requirement | Assessment | Notes |
|--------------------|------------|-------|
| **R1, R2:** Agents run only in a devcontainer or over SSH, never locally | **Met (with fixes)** | Enforced at `E1` (`Editor::agent_new`), `E2` (`AgentHost`), `E3` (`AgentEnvs`), `E4` (`assess`), and `E5` (`run_agent`). Needs [M-3](#m-3-opening-containerfake-from-the-command-line-leaves-current_dir-local-breaking-agent-new-and-p1s-planned-pty-tests) clarified for remote files opened with a local `:pwd`. |
| **R3:** Agent `terminal/create` commands and `terminal-auth` sign-in never run locally | **Gap in E7 ([H-1](#h-1-e7-guards-dispatcherdispatch-instead-of-the-live-terminal-sign-in-path-in-event_loopcarry_out-and-terminalscreenhand_over))** | `terminal/create` goes through `AgentEnvs` (`E6`, sound), but `terminal-auth` uses `ShellMode::Terminal`, which bypasses `Dispatcher::dispatch` completely. |
| **R4:** No config key, CLI flag, env var, Ex command, or Cargo feature (`test-util` included) disables the rule | **Met** | `D2` (no `test-util` bypass) is an excellent security decision because `--all-features` compiles `test-util`. Add [L-3](#l-3-document-trust-in-the-configured-local-container-engine-and-ssh-binaries-in-62) to §6.2. |
| **R5:** Multi-layer defense in depth | **Met (with [M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent), [M-5](#m-5-testslayeringrss-path-scanner-cannot-detect-single-ident-types-wildcard-imports-or-enviddefault-for-e8))** | Five runtime layers plus type-level `AgentHost` and static layering checks, once `E7` ([H-1](#h-1-e7-guards-dispatcherdispatch-instead-of-the-live-terminal-sign-in-path-in-event_loopcarry_out-and-terminalscreenhand_over)) and `tests/layering.rs` ([M-5](#m-5-testslayeringrss-path-scanner-cannot-detect-single-ident-types-wildcard-imports-or-enviddefault-for-e8)) are tightened. |
| **R6:** Same-user loopback SSH and shared guru/home directories are refused | **Partial ([M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers))** | Token probing directly tests read capability across POSIX hosts without relying on hostname heuristics, but must also probe `$HOME` (when `~/.config/guru` is absent or XDG dirs are local) and specify raw no-newline token framing. |
| **R7:** Only devcontainers count; host-takeover settings refused; weakened isolation confirmed per container ID | **Gaps ([H-2](#h-2-verify_mounts-strips-single-file-socket-mounts-and-unverified-mounts-from-inspectedmounts-blinding-container-findings), [H-3](#h-3-container-mount-path-checks-miss-descendant-guru-mounts-non-existent-localdirs-symlinks-spoofed-local_folder-roots-and-systemd-user-sockets), [H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou), [H-6](#h-6-startrequestacknowledged-omits-container_id-allowing-acknowledgements-to-carry-over-to-a-recreated-container-with-the-same-name))** | Two-tier model is well-chosen, but `verify_mounts` currently drops socket mounts, `StartRequest.acknowledged` drops `container_id`, `MountsGuruDir` is one-way, and `exec` targets mutable container names. |
| **R8:** No reach-back over guru's SSH connection (no agent, X11, or port forwarding) | **Gap ([H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou))** | Command-line `-o` flags precede `-F` / `ssh_config` in OpenSSH, which is sound for new masters, but `Session::resume_mux` can attach to an existing unhardened master socket unless the control-socket hash is salted. |
| **R9:** Actionable local guidance and devcontainer offer | **Met (with [M-3](#m-3-opening-containerfake-from-the-command-line-leaves-current_dir-local-breaking-agent-new-and-p1s-planned-pty-tests), [M-6](#m-6-p5-devcontainer-offer-needs-agent-name-validation-first-the-r12-idle-input-gate-busy-queue-cleanup-and-direct-invocation))** | Preserves the project trust gate before `devcontainer up` (`initializeCommand` runs locally). |
| **R10:** Non-blocking UI | **Risk in `Manager::start` ([H-5](#h-5-hostquestion-deadlocks-managerstart-risks-blocking-the-acp-manager-loop-and-survives-agent-stop-in-drop_agent_questions), [M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers))** | UI thread itself never blocks, but `agent_host_facts` must run in a cancellable spawned task (not inline on `Manager`'s command loop) with a bounded timeout on SSH probes. |
| **R11:** `Result` for external input; contracts repeated in function bodies for release builds (`D34`) | **Partial ([M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent))** | Needs `EnvHandle::agent_host_facts` contract/fallback, debug-panic vs. release-fallback separation in `AgentEnvs::resolve`, and a public/synchronous check for `run_agent`. |
| **R12:** Safe confirmation prompts (refuse-first, never answered by typeahead) | **Partial ([H-5](#h-5-hostquestion-deadlocks-managerstart-risks-blocking-the-acp-manager-loop-and-survives-agent-stop-in-drop_agent_questions), [M-6](#m-6-p5-devcontainer-offer-needs-agent-name-validation-first-the-r12-idle-input-gate-busy-queue-cleanup-and-direct-invocation))** | `Question::Host` uses `agents.questions` (`ready_for_check`), which is safe on entry, but must be closed on `:Agent stop`; P5's async `DevcontainerFound` prompt also needs the idle gate. |
| **R13:** No user data lost across bind-mounted buffers | **Gaps in P6 ([M-2](#m-2-p6-bind-mount-synchronization-leaves-local-buffers-dirty-after-questionkeep-skips-local-edits-on-agent-reject-and-ignores-shadowed-sub-mounts))** | Must handle local `is_modified()` state after `Question::Keep`, post-turn local edits before `:Agent reject`, and shadowed sub-mounts. |
| **R14, R15:** Fuzz targets for new external parsers and complete user/developer docs | **Met** | `fuzz_container_inspect` and `fuzz_probe_output` cover both external parsers; doc table (§10) covers `:help`, `README.md`, `AGENTS.md`, design, and security review. |

---

## 3. Detailed Findings

### H-1: E7 guards `Dispatcher::dispatch` instead of the live terminal sign-in path in `event_loop::carry_out` and `TerminalScreen::hand_over`

- **Severity:** High (Security / Defense-in-depth bypass on R3)
- **Plan References:** §3 ("Terminal sign-in"), §5.1, §5.3 (`E7`), §5.12, §6.1, §8 (`P1`), §9
- **Code Locations:**
  - [shell.rs](file:///workspaces/guru/src/core/editor/shell.rs#L447-L476) (`Editor::start_agent_shell`)
  - [event_loop.rs](file:///workspaces/guru/src/app/event_loop.rs#L229-L250) (`carry_out`)
  - [dispatch.rs](file:///workspaces/guru/src/app/dispatch.rs#L976-L984) (`Dispatcher::dispatch`)
  - [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L593-L611) (`run_with_terminal`) and [jobs.rs](file:///workspaces/guru/src/app/jobs.rs#L724-L737) (`TerminalScreen::hand_over`)
- **Problem:**
  Plan §5.3 (`E7`), §5.12, and §9 place the `ShellOrigin::AgentSignIn` local-environment guard in `app/dispatch.rs` (`Effect::RunShell`). However, `Editor::start_agent_shell` constructs `ShellJob` with `mode: ShellMode::Terminal { prompt: true }`. In [event_loop.rs](file:///workspaces/guru/src/app/event_loop.rs#L235), `carry_out` intercepts **every** terminal shell job before calling `dispatcher.dispatch`:
  ```rust
  Effect::RunShell(job) if matches!(job.mode, ShellMode::Terminal { .. }) => {
      let result = tokio::select! {
          result = screen.run_in_terminal(&job) => result,
          ...
      };
  ```
  `Dispatcher::dispatch` ([dispatch.rs](file:///workspaces/guru/src/app/dispatch.rs#L976-L984)) only runs `ShellMode::Captured` jobs through `JobRunner` and unconditionally rejects `ShellMode::Terminal` jobs with `"guru: shell commands cannot run here"`. Consequently, an `E7` check placed only in `Dispatcher::dispatch` **never executes on the real terminal sign-in path**: if a bug in the core ever emitted `Effect::RunShell` with `origin: ShellOrigin::AgentSignIn` and `env: EnvId::Local`, `TerminalScreen::hand_over` → `run_with_terminal` would release the TUI and spawn the sign-in command locally via `env.spawn(&spec)`.
- **Recommended Fix:**
  1. Factor the `E7` contract and release-mode `core::violation::report` fallback into a single public synchronous check function (for example, `jobs::check_shell_job(job: &ShellJob) -> Result<(), String>`), and call it at **every** `ShellJob` execution boundary:
     - in `event_loop::carry_out` (or at the very top of `TerminalScreen::hand_over`, **before** `self.release().await` so a refused job never tears down and redraws the terminal),
     - in `run_with_terminal`, and
     - in `Dispatcher::dispatch` / `JobRunner::start` (guarding captured jobs as well).
  2. Consider encoding the invariant in types too—for example, `ShellOrigin::AgentSignIn(AgentHost)` (or deriving `job.env` from `origin` when `AgentSignIn`)—while keeping the runtime boundary check on `ShellJob`.

---

### H-2: `verify_mounts` strips single-file socket mounts and unverified mounts from `Inspected.mounts`, blinding container findings

- **Severity:** High (Security — silent bypass of `MountsEngineSocket`, credential file mounts, and rootful container mount checks)
- **Plan References:** §3 ("Container environment"), §5.4, §5.7, §7 ("The container's facts come from the `inspect` that already runs on connect")
- **Code Locations:**
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L172-L190) (`Inspected`)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L226-L271) (`parse_inspect`)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L318-L335) (`verify_mounts`)
  - [hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L308-L330) (`dir_identity`, `container_sees`)
- **Problem:**
  On connect, `ContainerEnv::inspect` calls `parse_inspect` and immediately passes the result through `verify_mounts` before caching `Arc<Inspected>` in `self.state`:
  1. `verify_mounts` calls `hostpath::container_sees`, which opens both `source` and `/proc/{pid}/root/{destination}` with `OFlags::DIRECTORY` ([hostpath.rs](file:///workspaces/guru/src/env/hostpath.rs#L84)). **Every single-file bind mount and every Unix domain socket mount**—including `/run/user/1000/podman/podman.sock`, `/var/run/docker.sock`, `$SSH_AUTH_SOCK`, and `-v ~/.config/guru/config.toml:/tmp/c`—fails `OFlags::DIRECTORY` with `ENOTDIR` and is **removed from `inspected.mounts`**.
  2. Whenever `/proc/{pid}/ns/mnt` or `/proc/{pid}/root` cannot be read by guru's UID (rootful Docker, rootful Podman, `PidMode=host` where `own_mount_namespace` is `false`, or a remote engine), `verify_mounts` executes `inspected.mounts.clear()`, **discarding every bind mount** (including `-v /:/host` and `-v /home/me:/mnt`)!
  3. In addition, `parse_inspect` ([container.rs](file:///workspaces/guru/src/env/container.rs#L240-L243)) currently uses `container.get("Mounts").and_then(Value::as_array).into_iter().flatten()`, which silently treats a missing or malformed `"Mounts"` key as zero mounts rather than failing closed, and `.filter_map(...)` drops any bind mount whose `Destination` is invalid or whose `Source` is non-absolute without recording an error.

  If `ContainerEnv::agent_host_facts` builds `ContainerFacts.mounts` from the cached `Inspected.mounts`, engine socket mounts, SSH agent socket mounts, `PidMode=host` mounts, and all rootful Docker bind mounts will be completely invisible to `placement::assess`.
- **Recommended Fix:**
  - Keep two separate lists on `Inspected`:
    1. `verified_mounts: Vec<BindMount>` (filtered by `verify_mounts`, used **only** for the `hostpath` I/O shortcut and P6's `EnvInfo.mounts`), and
    2. `declared_mounts: Vec<RawBindMount>` (every bind mount from `inspect`, unfiltered by `verify_mounts`, used by `agent_host_facts` to build `ContainerFacts.mounts`).
  - Fail closed in `parse_inspect` (or `agent_host_facts`) if `"Mounts"` is missing or neither a JSON array nor `null`, or if any `"Type": "bind"` entry lacks valid string `"Source"` / `"Destination"` fields.

---

### H-3: Container mount path checks miss descendant guru mounts, non-existent `LocalDirs` symlinks, spoofed `local_folder` roots, and systemd user sockets

- **Severity:** High (Security — path canonicalization and containment bypasses in §5.4 and §5.7)
- **Plan References:** §5.4 (`LocalDirs`), §5.5 (`devcontainer.local_folder`), §5.7 ("Container findings"), §5.11 (`ContainerFacts`, `HostMount`, `LocalDirs`)
- **Code Locations:**
  - [paths.rs](file:///workspaces/guru/src/app/paths.rs#L148-L158) (`paths::resolve`)
  - [app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L865-L905) (`remote_setup`)
  - [trust.rs](file:///workspaces/guru/src/core/trust.rs#L107-L112) (`covers`)
  - [place.rs](file:///workspaces/guru/src/acp/place.rs#L84-L113) (`resolve`)
- **Problem:**
  Four path-resolution edge cases in §5.4 and §5.7 allow dangerous bind mounts to evade `Refuse` or `Ask`:
  1. **One-way containment for guru's own directories:** §5.7 refuses a container that *"Mounts one of guru's directories or a directory that contains one (configuration, state, runtime, cache, SSH control sockets)"*. A bind mount of a file or subdirectory **inside** a guru directory—such as `-v ~/.config/guru/config.toml:/tmp/c`, `-v ~/.local/state/guru/state.json:/tmp/s`, `-v ~/.local/state/guru/trust:/tmp/t`, or `-v /run/user/1000/guru/ssh/c-0123456789abcdef:/tmp/s`—neither equals nor contains the parent guru directory (`covers(&mount.source, &guru_dir)` is `false`). It would fall through to `HostFiles` (`Tier::Ask`) instead of `MountsGuruDir` (`Tier::Refuse`).
  2. **Non-existent `LocalDirs` paths vs. canonicalized mount sources:** At startup, `~/.config/guru`, `~/.cache/guru`, and inactive engine sockets (e.g., `/var/run/docker.sock` on Podman systems where `/var/run` is a symlink to `/run`) frequently do not exist on disk, so `std::fs::canonicalize` fails with `ENOENT`. On Linux systems where `$HOME` or `/var/run` traverses a symlink (such as `/home` → `/var/home` on Fedora Atomic/Silverblue, or corporate symlinked homes), keeping an un-canonicalized `LocalDirs` path (`/home/me/.config/guru` or `/var/run/docker.sock`) while canonicalizing `mount.source` (`/var/home/me/.config` or `/run/docker.sock`) causes `covers` to miss the overlap. The reverse happens if `devcontainer.local_folder` is not canonicalized the same way: the workspace bind mount itself falsely triggers `HostFiles`. Likewise, if `canonicalize` fails on a `mount.source` (for example, `EACCES` on `/root/secret` or `ENOENT` on a remote engine), dropping that mount would fail open.
  3. **Spoofed `devcontainer.local_folder` hiding credential mounts:** As §5.5 notes, anyone with engine access can set labels. If a container sets `devcontainer.local_folder=/home/me` (or `/`) *without* bind-mounting `/home/me` itself, and bind-mounts `/home/me/src/app` plus `/home/me/.ssh`, then `/home/me/.ssh` lies *inside* `devcontainer.local_folder`, so §5.7's *"Mounts host files outside the project folder (`devcontainer.local_folder`)"* never fires and `~/.ssh` is mounted with no warning at all. In addition, §5.11 collects `socket: bool` on `HostMount` (*"socket or not"*), yet §5.7 never uses `socket: bool` in any finding rule.
  4. **Missing Linux host-execution sockets and unset `XDG_RUNTIME_DIR`:** When `XDG_RUNTIME_DIR` is unset ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §8.2), rootless Podman and Docker still listen under `/run/user/{uid}/`. Furthermore, mounting `/run/user/{uid}/bus` (the user D-Bus session bus) or `/run/user/{uid}/systemd` allows a container process to invoke `org.freedesktop.systemd1` (`systemd-run --user`) and spawn arbitrary processes directly in the host user environment—an immediate host takeover identical in impact to `podman.sock` or `docker.sock`.
- **Recommended Fix:**
  - Check **bidirectional overlap** for guru directories: refuse whenever `covers(&mount.source, &guru_dir) || covers(&guru_dir, &mount.source)` (including the parent private `run` directory from `remote_setup` that holds both `askpass-{pid}.sock` and `ssh/`).
  - Canonicalize `LocalDirs`, `ContainerFacts.project`, and every `mount.source` with a shared **nearest-existing-ancestor canonicalizer** (resolving the deepest existing prefix via `std::fs::canonicalize` and lexically appending normalized remaining components). If a `mount.source` cannot be resolved due to `EACCES` or a symlink loop, keep its lexically normalized path and flag it conservatively—never drop it.
  - Reject `/`, `$HOME`, and any ancestor of `$HOME` or `LocalDirs` as `ContainerFacts.project` (treating `project` as `None`, matching devcontainer plan `D7`/`R12`), and always emit `Ask` findings for credential paths (`~/.ssh`, `$SSH_AUTH_SOCK`) and any live host Unix socket (`HostMount.socket == true`) even when inside `project`.
  - Always include `/run/user/{geteuid()}/podman/podman.sock` and `/run/user/{geteuid()}/docker.sock` regardless of whether `XDG_RUNTIME_DIR` is set, and add `/run/user/{geteuid()}/bus`, `/run/user/{geteuid()}/systemd`, and `/run/containerd/containerd.sock` (plus `$XDG_RUNTIME_DIR/{bus,systemd}` when set) to the `Tier::Refuse` host-control socket list.

---

### H-4: SSH mux socket reuse bypasses E9, and container `exec` by mutable name allows post-inspect container-swap TOCTOU

- **Severity:** High (Security — E9 forwarding bypass and container TOCTOU bypass)
- **Plan References:** §3, §5.3 (`E9`), §5.4 ("Caching"), §5.6, §5.7
- **Code Locations:**
  - [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L402-L410) (`SshEnv::control_paths`)
  - [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L495-L523) (`SshEnv::open`, `Session::resume_mux`)
  - [app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L865-L885) (`remote_setup` socket length budget)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L596-L629) (`ContainerEnv::inspected`) and [container.rs](file:///workspaces/guru/src/env/container.rs#L713-L728) (`ContainerEnv::exec_prefix`)
- **Problem:**
  1. **SSH mux master reuse (`Session::resume_mux`):** In OpenSSH multiplexing, `ForwardAgent`, `ForwardX11`, `LocalForward`, `RemoteForward`, and `DynamicForward` are configured on the **master** (`ssh -M`) when it connects; attaching via `Session::resume_mux` (which speaks the mux protocol directly over the Unix socket without running `ssh` for `spawn_process`) cannot strip connection-level remote/dynamic port forwardings or master-level forwarding permissions from an already-running master. In [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L502-L509), `SshEnv::open` attaches to an existing socket at `control_paths()` (`c-{16 hex}`) if `session.check().await.is_ok()` (for example, a master started within `ControlPersist=60` before upgrading from 0.1.2, or by another older guru process).
  2. **Container name-vs-ID TOCTOU:** `ContainerEnv` caches `Arc<Inspected>` in `self.state` once on connect and has no persistent connection that breaks when a container is removed and recreated under the same name. `ContainerEnv::exec_prefix` ([container.rs](file:///workspaces/guru/src/env/container.rs#L726)) passes `self.name.as_str()`—the mutable container name—to `<engine> exec`. If `container://app` is inspected while clean (`Id = A`), then replaced by a hostile or non-devcontainer `app` (`Id = B`, mounting `/`), `agent_host_facts` reads the cached clean facts of `A` while `run_agent` executes `<engine> exec -i -- app ...` inside `B`.
- **Recommended Fix:**
  1. **Salt the SSH control-socket hash:** Include a hardening tag in the BLAKE3 input of `SshEnv::control_paths` (e.g., hashing `"no-forward\0"` before `self.id.to_string()`), while keeping the `c-{16 hex}` filename length (19 bytes with `/`) so `remote_setup`'s `MAX_CONTROL_PATH` check in [app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L880) remains exact. Add `-o ForwardX11Trusted=no` and `-o Tunnel=no` alongside `-o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes` in `common_args`.
  2. **Pin `ContainerEnv` execution to the inspected `Id`:** Once `parse_inspect` reads `Id` (`P2`), store `id: String` in `Inspected` and pass `&inspected.id` (instead of `self.name.as_str()`) to `<engine> exec` in `spawn_process`, `checked`, `read_inside`, and `terminal_command`. If the container was recreated under the same name, `<engine> exec` against the old `Id` fails cleanly (triggering disconnect/re-inspect) instead of executing inside an uninspected container.

---

### H-5: `HostQuestion` deadlocks `Manager::start`, risks blocking the ACP manager loop, and survives `:Agent stop` in `drop_agent_questions`

- **Severity:** High (State-machine deadlock, service responsiveness, and stop/cancel race)
- **Plan References:** §2.3 (`R10`, `R12`), §4.5, §5.1, §5.3 (`E4`), §5.8
- **Code Locations:**
  - [acp/service.rs](file:///workspaces/guru/src/acp/service.rs#L710-L749) (`Manager::start`)
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L507-L531) (`Editor::drop_agent_questions`)
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1806-L1823) (`Editor::agent_stop`)
- **Problem:**
  Tracing the `Assessment::Ask` → `AgentEvent::HostQuestion` → `AgentCommand::Start` cycle through the existing ACP service and editor state machines exposes three bugs:
  1. **`Phase::Spawning` rejects the second `AgentCommand::Start`:** `Manager::start` ([acp/service.rs](file:///workspaces/guru/src/acp/service.rs#L714-L722)) rejects `Start` whenever `self.agents.get(&session).is_some_and(|a| a.phase != Phase::Down && !a.stopping)`, emitting `AgentEvent::Notice { text: "the agent is already running" }`. It then inserts `Agent` with `phase: Phase::Spawning`. If `HostQuestion` is emitted without resetting `agent.phase = Phase::Down` (or removing the `Agent` entry), then when the user chooses "Start anyway" and the core re-sends `AgentCommand::Start` (§5.8), `Manager::start` refuses it and leaves the session permanently stuck in `SessionState::Starting`.
  2. **Awaiting `agent_host_facts` inline in `Manager::start` blocks all sessions:** §5.3 (`E4`) places `assess` in `Manager::start` before spawning. Because `env.agent_host_facts(&local)` connects to SSH (up to `auth_timeout = 300s` during interactive askpass) or runs `<engine> inspect` (up to `TOOL_TIMEOUT = 60s`), awaiting it directly on `Manager`'s `tokio::select!` loop would stall every running agent session and prevent `AgentCommand::Stop` from cancelling an in-progress host check.
  3. **`drop_agent_questions` does not drop or close `Question::Host`:** In [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L507-L531), `drop_agent_questions` filters `self.agents.questions` only for `question.request().is_some()` and `Question::SignIn`, and only closes an active `self.prompt` when `q.request().is_some()`. Because `Question::Host` has no `RequestId`, running `:Agent stop` or `:Agent restart` while `Question::Host` is queued or displayed on screen leaves `Question::Host` alive; pressing `s` then sends `AgentCommand::Start` for a session the user already stopped! Conversely, when the user answers `r` / `<Esc>` / `<CR>` ("Refuse") on `Question::Host`, no process exists in `AcpService` to emit `StartFailed`, so the core itself must transition `session.state` from `SessionState::Starting` to `SessionState::Failed(...)`.
- **Recommended Fix:**
  - Run `env.agent_host_facts(&local)` and `placement::assess` inside the spawned per-session task in `self.tasks`, wired to a `CancellationToken` stored in `agent.kill` before spawning so `AgentCommand::Stop` cancels the host check immediately.
  - Report `Internal::HostQuestion` back to `Manager`; when `Manager` handles `Internal::HostQuestion` (for the current `generation` and `!agent.stopping`), transition `agent.phase = Phase::Down` (or remove the `Agent` entry) before emitting `AgentEvent::HostQuestion`.
  - Update `drop_agent_questions` to drop `Question::Host` (and `Question::SignIn`) from **both** `self.agents.questions` and an active `self.prompt`.
  - In `agent_answered` for `Question::Host`: ignore the answer if `session.state != SessionState::Starting`; on `Refuse` (`picked == 0`), set `session.state = SessionState::Failed(...)`, record the transcript note, show the single-line error, and refresh `agent_header(id)`.

---

### H-6: `StartRequest.acknowledged` omits `container_id`, allowing acknowledgements to carry over to a recreated container with the same name

- **Severity:** High (Security — violates §4.5 container-ID scoping of acknowledgements)
- **Plan References:** §4.5 (*"A container made again under the same name has a new id, so guru asks again"*), §5.8, §5.11, §6.1, §9
- **Problem:**
  In §5.11, `StartRequest` gains `acknowledged: Vec<Finding>` (with no `container_id`), and `placement::assess(facts: &HostFacts, local: &LocalDirs, acknowledged: &[Finding])` takes no `container_id`. Meanwhile, §5.8 states:
  > *"Later sessions in the same container, and `:Agent restart`, send the remembered acknowledgements with their `Start`, so guru does not ask again."*

  In the core, a tab page's working directory only knows `AgentHost` (`container://guru-dev`, the container *name*), not the container's 64-hex `Id`. If `container://guru-dev` (`Id = aaa111`, privileged) is acknowledged by the user, then removed and recreated under the same name (`Id = bbb222`, also privileged), and reconnected (`:Remote reconnect` or after idle disconnect), `:Agent restart` or a new `:Agent new` in `container://guru-dev` will send `StartRequest { acknowledged: vec![Finding::Privileged], .. }`. Because `StartRequest` and `assess` carry no `container_id`, `AcpService` passes `[Finding::Privileged]` straight to `assess` against `bbb222`'s facts, and `assess` returns `Assessment::Allowed` **without asking again**—directly breaking §4.5.
- **Recommended Fix:**
  - Introduce a small struct in `core::agent::placement`:
    ```rust
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Acknowledged {
        pub container_id: String,
        pub findings: Vec<Finding>,
    }
    ```
  - Use `acknowledged: Option<Acknowledged>` on `StartRequest` and `acknowledged: Option<&Acknowledged>` in `placement::assess`. Inside `assess`, treat `acknowledged` as empty whenever `ack.container_id != container_facts.id`.
  - In `AgentState`, remember both `host_containers: HashMap<AgentHost, String>` (updated when `HostQuestion` arrives) and `acknowledged: HashMap<String, Vec<Finding>>`, so subsequent starts in `host` attach `Acknowledged { container_id, findings }`, which `assess` honors if and only if `container://name` still resolves to that exact container `Id`.

---

### M-1: SSH probe misses shared NFS `$HOME`, lacks a command timeout, and underspecifies newline framing and atomic probe-file helpers

- **Severity:** Medium (Security / Error Handling & Resilience)
- **Plan References:** §3.1, §5.6, §6.1, §7, §9
- **Code Locations:**
  - [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L1205-L1265) (`SshEnv::spawn_process`)
  - [paths.rs](file:///workspaces/guru/src/app/paths.rs#L229-L280) (`open_private_file`)
  - [persist/store.rs](file:///workspaces/guru/src/persist/store.rs#L230-L256) (`write_private`)
- **Problem:**
  1. **Shared NFS `$HOME` missed when `~/.config/guru` is absent or XDG directories are local:** §3.1 lists *"A host that shares the home directory over NFS"* as a primary threat, yet §5.6 probes only `control_dir`, `state_dir`, and `config_dir` (*"if it exists"*). On cluster and enterprise Linux setups where `XDG_STATE_HOME` points to local scratch storage and `~/.config/guru` has not been created yet (or `XDG_CONFIG_HOME` is also local), a shared NFS `$HOME` is not probed at all—allowing a remote agent to create `~/.config/guru/config.toml` or write `~/.bashrc` / `~/.ssh/config` (`ProxyCommand`) and gain local code execution.
  2. **Probe command has no timeout:** Unlike `ContainerEnv::engine` (`TOOL_TIMEOUT = 60s`), `SshEnv::spawn_process` puts no timeout on remote execution. If a remote shell or stale NFS mount blocks during `cat`, `agent_host_facts` hangs indefinitely ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §9 requires `tokio::time::timeout` on all inter-process and network requests).
  3. **Token newline framing & distinct tokens:** The proposed command `for f; do cat -- "$f" 2>/dev/null; printf '\n'; done` appends `\n` after `cat`. If the local probe file is written with a trailing `\n`, a matching file outputs `<token>\n\n` (two lines), producing 4 lines instead of 3 and failing with `PlacementError::Unchecked` instead of `SameMachine` / `SharedDirectory`. Each directory probed must also receive its **own** independent 256-bit token so lines cannot alias when two directories overlap (e.g., when `control_dir` falls back to `$XDG_STATE_HOME/guru/run/ssh`).
  4. **Missing `O_EXCL | O_NOFOLLOW` helper and per-connection error caching:** §5.6 states that probe creation *"uses the private-file helpers of `persist::store` and `app::paths`"*, but `paths::open_private_file` uses `O_APPEND` without `O_EXCL` and `store::write_private` writes `{name}.{pid}.tmp` and renames + `fsync`s the directory. Also, if `SshEnv` caches `agent_host_facts` per `Connection`, caching an `Err` from a transient timeout would permanently break agent starts on an otherwise healthy connection.
- **Recommended Fix:**
  - Add a fourth probe in `$HOME` (or probe `$XDG_CONFIG_HOME` / `$HOME` whenever `config_dir` does not exist and `$HOME` is locally writable) so shared NFS home directories are detected even without an existing `~/.config/guru`.
  - Write each probe file with a **distinct** 64-byte hex token and **no trailing newline** (and never log token values), using a dedicated helper that opens the parent directory with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW` (verifying `uid == geteuid()`), creates `.guru-probe-{random}` via `openat` with `O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC` and mode `0600`, and removes it via `unlinkat` in a drop/cleanup guard and on startup.
  - Wrap the remote probe process in `tokio::time::timeout` (e.g., 15 seconds), killing the remote child and failing closed (`PlacementError::Unchecked`) on timeout, and cache only `Ok(SshFacts)` inside `SshEnv`'s `Connection` behind an async mutex/cell so concurrent session starts coalesce onto one probe run.

---

### M-2: P6 bind-mount synchronization leaves local buffers dirty after `Question::Keep`, skips local edits on `:Agent reject`, and ignores shadowed sub-mounts

- **Severity:** Medium (Data integrity / R13 user-data protection)
- **Plan References:** §2.3 (`R13`), §5.10, §5.11 (`EnvInfo.mounts`), §8 (`P6`)
- **Code Locations:**
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L176-L291) (`Editor::agent_write`, `Editor::agent_write_over`)
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L701-L751) (`Editor::agent_restore_file`)
  - [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L928-L953) (`Editor::agent_serve_read`), [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1899-L1950) (`Editor::agent_add`), and [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L2006-L2055) (`Editor::agent_send_now`)
  - [container.rs](file:///workspaces/guru/src/env/container.rs#L254-L271) and [container.rs](file:///workspaces/guru/src/env/container.rs#L1696-L1713) (`mount_points` shadowing)
- **Problem:**
  Four concrete gaps exist in §5.10 when a file is open as both local buffer `H` (`/home/me/src/app/src/lib.rs`) and container path `P` (`container://app/workspaces/app/src/lib.rs`):
  1. **Second W12 prompt and stale modified buffer after answering "Agent's" on `Question::Keep`:** §5.10 relies on the file watcher to reload `H` after an agent write. However, when `H` has unsaved changes (`is_modified() == true`) and the user answers **"Agent's"** ("take the agent's (your changes are lost)") on `Question::Keep`, `agent_write_over` updates only container buffer `P`—leaving `H` marked `is_modified() == true`. When the file watcher subsequently sees the disk write on `H`, `'autoread'` refuses to reload a modified buffer and pops up a **second, contradictory W12 `FileChanged` prompt** whose default (`<Esc>` / `<CR>`) keeps the discarded text in `H`!
  2. **`:Agent reject` overwrites unsaved local edits without asking:** If the user edits local buffer `H` *after* an agent turn wrote `P`, and then runs `:Agent reject`, `agent_restore_file` checks only `location_P` for post-turn edits (`buffers_modified_at(&location_P)`). It will write the pre-turn contents to disk right underneath the user's unsaved changes in `H` without asking `Question::RestoreChanged`.
  3. **Shadowed mount points inside a verified mount (`Review M7 H-1`):** If `/workspaces/app` is a verified bind mount to `/home/me/src/app`, while `/workspaces/app/override.toml` (or a subdirectory) is a separate unverified single-file or volume mount on top of it, mapping purely via `EnvInfo.mounts` will falsely map `container://app/workspaces/app/override.toml` to `/home/me/src/app/override.toml`—a different file that the container does not see! `ContainerEnv::host_path` specifically checks `inspected.mount_points` to prevent this.
  4. **Reads and `:Agent add` from the local tab:** Running `:Agent add` while focused on local buffer `H` embeds `Location::local("/home/me/src/app/src/lib.rs")` into `PromptBlock::Link` / `Resource`, sending a host path that does not exist inside the container; and `agent_serve_read` (if the user picked "Ignore and send" on `CleanStart`) misses unsaved buffer text held in `H`.
- **Recommended Fix:**
  - Include shadowed `mount_points: Vec<EnvPath>` alongside `mounts: Vec<MountMap>` in `EnvInfo` (or exclude paths under a more-specific non-mapped mount point inside the mapping helper) so shadowed mounts never mis-map `P ↔ H`.
  - When the user chooses **"Agent's"** on `Question::Keep` and a mapped local buffer `H` is open, update `H`'s content (or clear its modified state and trigger a reload) in lockstep with `P`.
  - Check any mapped local buffer `H` in `agent_restore_file` (`:Agent reject`) so post-turn edits in `H` trigger `Question::RestoreChanged`, and map `H → P` in `:Agent add` and `agent_serve_read` when `H` lies inside the session container's verified mounts.

---

### M-3: Opening `container://fake/…` from the command line leaves `current_dir()` local, breaking `:Agent new` and P1's planned `pty` tests

- **Severity:** Medium (Design UX & Test Plan correctness)
- **Plan References:** §4.1, §4.2, §8 (`P1`, lines 706–708)
- **Code Locations:**
  - [app/mod.rs](file:///workspaces/guru/src/app/mod.rs#L319-L321) (`editor_config.cwd`)
  - [core/editor/mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L767-L796) (`Editor::open`)
  - [core/editor/windows.rs](file:///workspaces/guru/src/core/editor/windows.rs#L194-L199) (`Editor::current_dir`)
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L332-L355) (`Editor::agent_new`)
- **Problem:**
  Plan §8 (`P1`) states:
  > *"The agent tests in `tests/pty.rs` run guru with `[container] engine` set to a fake engine script ... and open the file as `container://fake/…`."*

  When guru is launched as `guru container://fake/work/file.rs` (or `guru ssh://host/work/file.rs`, or `:e container://...`), `Editor::open` opens the buffer at that remote `Location`, **without changing `self.cwd` or `self.tab.cwd`**, which remain the local directory where `guru` started (`std::env::current_dir()`). Because `Editor::agent_new` reads `self.current_dir()`—not the current buffer's `Location`—`root.env` is `EnvId::Local`, and `E1` will refuse `:Agent new`! Both the planned `tests/pty.rs` migration and any user who runs `guru ssh://host/project/main.rs` without `:Remote ssh` / `:Container attach` / `:tcd` will hit the local refusal message while looking directly at a remote buffer.
- **Recommended Fix:**
  - Keep `D24` explicit (`:Agent new` uses the tab page's working directory as the project root), **and**:
    1. When `E1` refuses `:Agent new` because `current_dir()` is local *while the current buffer's location is already an `ssh://` or `container://` path*, tailor the refusal message to tell the user why and how to switch the tab's directory (for example: `guru: the working directory is local ({cwd}); use :tcd {buffer_dir} (or :Remote ssh / :Container attach) to run an agent in {buffer_env}`).
    2. Note in §8 (`P1`) that `tests/pty.rs` must either `:tcd container://fake/{dir}` or connect via `:Container attach fake` before running `:Agent new`.

---

### M-4: Contract and error-type mismatches in `PlacementError::Local`, `EnvHandle::agent_host_facts`, `AgentEnvs::resolve`, and `run_agent`

- **Severity:** Medium (Error Handling & Design-by-Contract compliance — [AGENTS.md](file:///workspaces/guru/AGENTS.md) §6.1, §7.1–§7.5, §13)
- **Plan References:** §5.11, §5.12, §5.13, §8 (`P1`, `P2`), §9
- **Code Locations:**
  - [env/mod.rs](file:///workspaces/guru/src/env/mod.rs#L48-L82) (`EnvOp`) and [env/mod.rs](file:///workspaces/guru/src/env/mod.rs#L933-L1015) (`EnvHandle` contract pattern)
  - [core/agent/protocol.rs](file:///workspaces/guru/src/core/agent/protocol.rs#L843-L905) (`AgentEvent::session` and manual `fmt::Debug`)
  - [tests/release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs) and [src/testing/conformance.rs](file:///workspaces/guru/src/testing/conformance.rs)
- **Problem:**
  1. **`PlacementError::Local` carries data that its constructors do not have:** §5.13 specifies that `PlacementError::Local` carries *"The working directory"*, whereas §5.11 defines `impl TryFrom<EnvId> for AgentHost { type Error = PlacementError; }` and `assess(&HostFacts::Local, ...) -> Assessment::Refused(PlacementError)`. Neither `EnvId::Local` nor `HostFacts::Local` contains a working-directory path.
  2. **`EnvHandle::agent_host_facts` contract is missing from §5.12, and `conformance.rs` is omitted:** §5.11 states that `EnvHandle` *"Gains a facade method with the contracts of §5.12"*, but §5.12 omits `EnvHandle::agent_host_facts` completely, `EnvOp` has no host-check operation variant for `EnvError`, and §8/§9 do not update `src/testing/conformance.rs` ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §7.2, §13).
  3. **`AgentEnvs::resolve`'s body fallback suppresses its own `#[ensures]` in debug builds:** In §5.12, `AgentEnvs::resolve` has `ensures(ret.as_ref().is_none_or(|e| !e.id().is_local()), ...)` AND in its body checks `is_local()`, logs `violation::report`, and returns `None`. Because the body returns `None` *before* `#[ensures]` evaluates `ret`, `ret.is_none_or(...)` evaluates to `true` in debug builds—so a contract violation **never panics in debug/test builds** (violating [AGENTS.md](file:///workspaces/guru/AGENTS.md) §7.1 & §7.5), while adding a `#[requires]` panic helper would make §9's debug unit test (`acp/tests.rs`: *"`AgentEnvs` never gives the local environment, even from a resolver that does"*) panic unless marked `#[should_panic]`!
  4. **`run_agent` is a private `async fn`:** [AGENTS.md](file:///workspaces/guru/AGENTS.md) §7.2 warns against `contracts` macros directly on `async fn`, and [tests/release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs) is an integration test crate that can call only `pub` items.
  5. **Manual trait implementations on `AgentEvent`:** `AgentEvent` in [protocol.rs](file:///workspaces/guru/src/core/agent/protocol.rs#L843-L905) has manual `session(&self)` and `fmt::Debug` implementations (hiding sensitive payloads); adding `AgentEvent::HostQuestion` requires updating both.
- **Recommended Fix:**
  - Make `PlacementError::Local` a unit variant (or carry `Option<EnvPath>`), and use structured types (`ContainerName`, `AgentHost`, `Vec<Finding>`) across all `PlacementError` variants ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §6.1).
  - Add `EnvOp::HostCheck` (displaying as `"check agent host"`), add `agent_host_facts` to `src/testing/conformance.rs`, and guard `EnvHandle::agent_host_facts` so that an `Ok(facts)` whose variant disagrees with `self.id()` (`Local` vs. `Ssh` vs. `Container`) triggers a synchronous `#[requires]` helper (panicking in debug) and returns a fail-closed `Err(EnvError)` with `violation::report` in release builds.
  - Follow [env/mod.rs](file:///workspaces/guru/src/env/mod.rs#L933-L1012)'s exact contract pattern for `AgentEnvs::resolve` and `run_agent`: invoke a synchronous `#[requires(!env.id().is_local(), "...")] fn check_agent_env(env: &EnvHandle)` helper first, followed immediately by `if env.id().is_local() { violation::report(...); return ...; }`. Test the debug panic with `#[should_panic]` in unit tests ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §7.5) and the non-panicking refusal + log in `tests/release_contracts.rs` (via `AgentEnvs::resolve` and `AcpService::start`).

---

### M-5: `tests/layering.rs`'s path scanner cannot detect single-ident types, wildcard imports, or `EnvId::default()` for E8

- **Severity:** Medium (Static verification gap in `E8`)
- **Plan References:** §5.3 (`E8`), §6.1, §9
- **Code Locations:**
  - [tests/layering.rs](file:///workspaces/guru/tests/layering.rs#L257-L342) (`collect_paths`, `violations`)
  - [src/core/location.rs](file:///workspaces/guru/src/core/location.rs#L32-L40) (`#[derive(..., Default)] pub enum EnvId { #[default] Local, ... }`)
  - [src/acp/service.rs](file:///workspaces/guru/src/acp/service.rs#L2094) (inline unit test currently using `EnvId::Local`)
- **Problem:**
  Plan §5.3 (`E8`) states that `tests/layering.rs` will fail if files under `src/acp/` name `LocalEnv`, `EnvRegistry`, or `EnvId::Local`, *"also as bare names after a `use`"*. However, `tests/layering.rs` as currently built:
  1. Ignores all single-identifier expressions/types (`if path.len() > 1` at [layering.rs](file:///workspaces/guru/tests/layering.rs#L308)), and ignores `*` tokens in `use` statements (`use crate::env::*;` followed by `LocalEnv` or `use crate::core::location::EnvId::*;` followed by `Local` produces no violation).
  2. Matches forbidden rules by **prefix** only (`path == f || path.starts_with(&format!("{f}::"))` at [layering.rs](file:///workspaces/guru/tests/layering.rs#L329)), so a bare forbidden entry `"LocalEnv"` would not match `"crate::env::LocalEnv"` or `"super::LocalEnv"`.
  3. Does not catch `EnvId::default()`, which returns `EnvId::Local` without naming `Local`!
  4. Scans all `.rs` files in `src/acp/`, including `src/acp/tests.rs` and inline `#[cfg(test)]` blocks.
- **Recommended Fix:**
  - Extend `tests/layering.rs` with an identifier/suffix check for `src/acp/` that inspects every `Token::Ident` and expanded path after stripping comments and strings: forbid `LocalEnv` and `EnvRegistry` anywhere as an identifier, forbid `EnvId::Local`, `EnvId::default`, and glob imports from `env` or `EnvId`, and add scanner unit tests in `tests/layering.rs::scanner` covering `use crate::env::*;`, `EnvId::default()`, and bare `LocalEnv`.
  - Update the inline test in [acp/service.rs](file:///workspaces/guru/src/acp/service.rs#L2094) to use an `AgentHost` (`"container://fake".parse()`), and construct the buggy local-returning `EnvResolver` in `acp/tests.rs` via `MemoryEnv::new()` (which yields a local `EnvHandle` without naming `LocalEnv` or `EnvId::Local`) or in `tests/release_contracts.rs`.

---

### M-6: P5 devcontainer offer needs agent-name validation first, the R12 idle-input gate, busy-queue cleanup, and direct invocation

- **Severity:** Medium (UX, Error Handling & Input Safety)
- **Plan References:** §2.3 (`R10`, `R12`), §4.2, §5.9, §8 (`P5`)
- **Code Locations:**
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L332-L355) (`Editor::agent_new`)
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L992-L1005) (`Editor::next_agent_question`)
  - [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) (§5.6.1, §15 findings #3 and #4)
- **Problem:**
  1. **Validation order:** If `E1` / `Effect::FindDevcontainer` runs before checking `self.agents.config.get(&name)`, typing `:Agent new typo` in a local project with a `.devcontainer/devcontainer.json` would prompt to build and start the devcontainer, and only fail minutes later with `no agent named typo`.
  2. **Async prompt collision (`R12`):** `Effect::FindDevcontainer` runs asynchronously in the file service. By the time `ServiceMessage::DevcontainerFound` arrives, a mapping, macro, typeahead sequence, picker, or Insert-mode keystroke may be active. Calling `self.ask(...)` immediately would allow a key typed for another command (such as Normal-mode `s` = substitute character!) to answer `(S)tart devcontainer and run {name} there`.
  3. **Busy file service / concurrent `:Container up`:** If the file-service queue is full when `FindDevcontainer` is dispatched, or if `:Container up` is already running, `Pending::Agent { name }` could be left stranded and trigger unexpectedly on a later container connection.
  4. **Ex command injection via agent name:** §4.2 says *"Once that tab page has connected, `:Agent new {name}` runs in it."* Because `<name>` comes from `[agents.<name>]` in TOML, a quoted key containing spaces or `|` (e.g., `[agents."my agent"]`) would misparse if passed through `run_ex(&format!("Agent new {name}"))`.
- **Recommended Fix:**
  - Validate `self.agents.config.get(&name)` and `self.current_dir()` **before** `E1` / `Effect::FindDevcontainer`.
  - Gate the P5 prompt on the same idle Normal-mode condition as devcontainer plan §5.6.1 / `ready_for_check()` (queuing it until safe, or cancelling/reporting if interrupted), and clear `Pending::Agent` whenever `DevcontainerFound` returns an error or busy failure, or when `:Container up` fails or is refused at the trust prompt.
  - When the started devcontainer tab connects, call `self.agent_new(Some(&name))` directly in Rust rather than formatting an Ex command string.

---

### L-1: Docker and Podman `inspect` variations (`null` arrays, colon-delimited `SecurityOpt`, Podman `unmask`/`systempaths`, and `ns:` modes)

- **Severity:** Low (Engine Compatibility & Isolation Coverage)
- **Plan References:** §5.7, §8 (`P4`), §14
- **Problem:**
  1. Both Docker and Podman frequently serialize unset array fields in `HostConfig` as explicit JSON `null` (`"CapAdd": null`, `"Devices": null`, `"SecurityOpt": null`), whereas §5.7 mentions only omitted keys.
  2. Docker accepts both `=` and `:` for all `SecurityOpt` entries (`seccomp:unconfined`, `apparmor:unconfined`), while §5.7 mentions `:` only for `label:disable`. Podman also supports `systempaths=unconfined` and `unmask=ALL` / `unmask=/proc/...`, which expose masked kernel interfaces (`/proc/kcore`, `/proc/sysrq-trigger`, `/sys/firmware`).
  3. Podman supports `ns:/path/to/ns` on `PidMode`, `NetworkMode`, and `IpcMode`, attaching a container directly to a host namespace path without setting the string `"host"`.
- **Recommended Fix:**
  - Treat JSON `null` on `CapAdd`, `Devices`, and `SecurityOpt` as empty, while failing closed if `HostConfig` itself is missing, `null`, or not an object, or if any present field has an unexpected JSON type.
  - Parse `SecurityOpt` entries by splitting on either `=` or `:`, flagging `seccomp`=`unconfined`, `apparmor`=`unconfined`, `label`=`disable`, `systempaths`=`unconfined`, and `unmask`.
  - Flag `ns:*` alongside `"host"` on `PidMode`, `NetworkMode`, and `IpcMode` (and consider `CgroupnsMode == "host"`).

---

### L-2: Multi-line findings scroll headers off `draw_prompt` and render `^J` in single-line `Editor::error`

- **Severity:** Low (UI / Error Presentation)
- **Plan References:** §4.5, §4.7, §5.13
- **Code Locations:**
  - [ui/render.rs](file:///workspaces/guru/src/ui/render.rs#L1747) (single-line status/error bar)
  - [ui/render.rs](file:///workspaces/guru/src/ui/render.rs#L1942-L1973) (`draw_prompt`)
  - [core/editor/agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L568-L576) (`AgentEvent::StartFailed`)
- **Problem:**
  1. `draw_prompt` keeps only the **last** `area.height` wrapped rows so the choice line stays on screen. On a 24-row terminal, a container with `Privileged` plus 25 `HostFiles` bind mounts would scroll the container name and `- it is privileged` off the top of the screen, showing only the trailing mount lines above `[R]efuse, (S)tart anyway:`.
  2. `AgentEvent::StartFailed` writes `error` both to the transcript (`self.agent_note`) and to `self.error(...)`. Because `self.error` is drawn on a single row via `sanitize_to_width`, a multi-line `PlacementError::GivesControl` message renders literal `^J` separators across the status bar.
- **Recommended Fix:**
  - Sort `Finding`s by descending risk (`Privileged`, `HostNamespace`, `Unconfined`, `Devices`, `CapAdd`, credential/socket `HostFiles`, other `HostFiles`), cap the bullet list inside `Prompt.message` (e.g., first 8–10 items plus `… and {n} more (see the agent transcript)`), and log the full list to the session transcript before asking.
  - In `AgentEvent::StartFailed`, pass only the first line (or a single-line summary pointing to the transcript) to `self.error(...)`, while keeping the full multi-line explanation in `self.agent_note(...)`.

---

### L-3: Document trust in the configured local `[container] engine` and `ssh` binaries in §6.2

- **Severity:** Low (Threat-Model Documentation)
- **Plan References:** §2.2 (`R4`), §6.1, §6.2, §8 (`P1`)
- **Problem:**
  `R4` states that no key in the user's configuration turns the rule off, while §8 (`P1`) runs `tests/pty.rs` by pointing `[container] engine` in the test's `config.toml` at a local fake-engine shell script whose `exec` runs the fake agent locally. Because `~/.config/guru/config.toml` is already the user's local execution boundary (`[editor] shell`, `[make]`, `[language_servers]`, etc.) and `.guru/config.toml` already rejects `[container]` and `[remote]` ([config/project.rs](file:///workspaces/guru/src/config/project.rs#L26-L39), `G21`), this is consistent with guru's security model—but leaving that trust assumption implicit makes §8 (`P1`) look at first glance like a configuration bypass of `R4`.
- **Recommended Fix:**
  - Add a bullet to §6.2 ("What remains"): guru trusts the local container engine (`[container] engine`) and `ssh` program installed/configured by the user on this machine to isolate containers and report `inspect` honestly (and note that `[container]` and `[remote]` remain forbidden in project `.guru/config.toml` files).

---

## 4. Error Handling & Design-by-Contract Assessment

| Dimension | Plan Design | Review Verdict & Required Refinements |
|-----------|-------------|---------------------------------------|
| **`Result` vs. Contracts ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §7.1)** | `AgentHost::try_from`, `parse_inspect`, and `parse_probe_output` return `Result`; internal invariants use `contracts`. | **Sound**, once `PlacementError::Local` drops the unavailable working-directory field ([M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent)). |
| **Crate Error Aggregation ([tests/error_types.rs](file:///workspaces/guru/tests/error_types.rs))** | `PlacementError` and `ProbeError` derive `thiserror::Error` and convert into `guru::Error` via `#[from]`. | **Sound.** Keep structured fields (`ContainerName`, `AgentHost`, `SshHost`) rather than pre-formatted `String`s where possible, and keep messages lowercase without trailing punctuation ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §6.1). |
| **Release-Build Fallbacks (`D34`, [tests/release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs))** | `AgentEnvs::resolve`, `run_agent`, and `RunShell` repeat checks in their bodies and call `core::violation::report`. | **Needs refinement ([H-1](#h-1-e7-guards-dispatcherdispatch-instead-of-the-live-terminal-sign-in-path-in-event_loopcarry_out-and-terminalscreenhand_over), [M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent)):** Call a synchronous `#[requires]` helper *before* the release `if ... { violation::report(...); return ...; }` block so debug builds still panic on contract violations; move `E7` to cover `TerminalScreen` / `event_loop`; and add `EnvHandle::agent_host_facts`'s kind-consistency check. |
| **Fail-Closed Defaults** | `Environment::agent_host_facts` defaults to `Err`; missing `HostConfig` or unreadable SSH probes return `PlacementError::Unchecked`. | **Strong.** Also fail closed when `inspect`'s `"Mounts"` is missing or malformed ([H-2](#h-2-verify_mounts-strips-single-file-socket-mounts-and-unverified-mounts-from-inspectedmounts-blinding-container-findings)) or when a mount's host source fails `stat`/`canonicalize` with `EACCES` ([H-3](#h-3-container-mount-path-checks-miss-descendant-guru-mounts-non-existent-localdirs-symlinks-spoofed-local_folder-roots-and-systemd-user-sockets)). |
| **Timeouts & Cancellation ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §9)** | Container `inspect` uses `TOOL_TIMEOUT` (60s). | **Needs refinement ([H-5](#h-5-hostquestion-deadlocks-managerstart-risks-blocking-the-acp-manager-loop-and-survives-agent-stop-in-drop_agent_questions), [M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers)):** Add an explicit `tokio::time::timeout` around the SSH probe command, run `agent_host_facts` inside a cancellable per-session task, and do not cache `Err` results on `SshEnv`'s `Connection`. |
| **Channel Backpressure & Cleanup** | Reuses `AcpService::send` (`agent_busy`) and `FileRequest` channels; cleans up `.guru-probe-*` after use and at startup. | **Needs refinement ([H-5](#h-5-hostquestion-deadlocks-managerstart-risks-blocking-the-acp-manager-loop-and-survives-agent-stop-in-drop_agent_questions), [M-6](#m-6-p5-devcontainer-offer-needs-agent-name-validation-first-the-r12-idle-input-gate-busy-queue-cleanup-and-direct-invocation)):** Reset `Agent.phase = Phase::Down` on `HostQuestion`, clear `Pending::Agent` on file-service queue saturation, and use `unlinkat` without following symlinks for probe cleanup. |

---

## 5. Security Assessment

| Threat Surface | Mitigation Quality | Residual Gaps to Close in Plan |
|----------------|--------------------|--------------------------------|
| **Direct local spawn (`:Agent new`, `terminal/create`, `terminal-auth`)** | Strong on `Start` and `terminal/create` (`AgentHost` + `AgentEnvs` + `run_agent`). | Close `E7` bypass on `ShellMode::Terminal` in `event_loop.rs` / `jobs.rs` ([H-1](#h-1-e7-guards-dispatcherdispatch-instead-of-the-live-terminal-sign-in-path-in-event_loopcarry_out-and-terminalscreenhand_over)) and tighten `tests/layering.rs` ([M-5](#m-5-testslayeringrss-path-scanner-cannot-detect-single-ident-types-wildcard-imports-or-enviddefault-for-e8)). |
| **SSH loopback & shared filesystems (`ssh://localhost`, NFS homes)** | Token probes avoid DNS/alias spoofing and work across POSIX shells. | Add `$HOME` probe for NFS homes without `~/.config/guru`, fix no-newline token framing, use distinct tokens per directory, and open/clean probe files with `O_NOFOLLOW \| O_EXCL` ([M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers)). |
| **SSH reach-back (`ForwardAgent`, `RemoteForward`, `DynamicForward`, `ForwardX11`)** | Command-line `-o` options override `ssh_config` on new connections. | Salt `control_paths()` hash so `Session::resume_mux` never reuses an unhardened pre-0.2.0 `ControlPersist` master; add `-o Tunnel=no` and `-o ForwardX11Trusted=no` ([H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou)). |
| **Container host takeover (mounts of `/`, `$HOME`, guru dirs, sockets)** | Two-tier `Refuse` / `Ask` classification is clear and fail-closed on missing `HostConfig`. | Preserve raw unfiltered bind mounts before `verify_mounts` ([H-2](#h-2-verify_mounts-strips-single-file-socket-mounts-and-unverified-mounts-from-inspectedmounts-blinding-container-findings)); check bidirectional guru-dir containment, ancestor-canonicalize non-existent `LocalDirs`, reject `$HOME`/`/` as `devcontainer.local_folder`, and refuse `/run/user/{uid}/{bus,systemd}` ([H-3](#h-3-container-mount-path-checks-miss-descendant-guru-mounts-non-existent-localdirs-symlinks-spoofed-local_folder-roots-and-systemd-user-sockets)). |
| **Container swap / recreation under the same name** | Plan intends per-container-ID scoping (§4.5). | Bind `StartRequest.acknowledged` and `assess` to `container_id` ([H-6](#h-6-startrequestacknowledged-omits-container_id-allowing-acknowledgements-to-carry-over-to-a-recreated-container-with-the-same-name)), and target `&inspected.id` instead of `self.name` in `ContainerEnv::exec_prefix` ([H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou)). |
| **Terminal / UI injection & malformed external output** | `make_visible` on untrusted strings; bounded reads; new fuzz targets `fuzz_container_inspect` and `fuzz_probe_output`. | Sanitize every interpolated path, capability, `SecurityOpt`, and container name before multi-line join so `\n` cannot forge prompt lines; cap prompt lines so top-severity findings cannot scroll off 24-row terminals ([L-2](#l-2-multi-line-findings-scroll-headers-off-draw_prompt-and-render-j-in-single-line-editorerror)). |
| **Secret & log hygiene** | Reuses `random_token` (256-bit `getrandom`) and private `0600`/`0700` files. | Ensure probe tokens never appear in `ProbeError`, `EnvError`, `Debug` impls, or `tracing` logs, and update `AgentEvent`'s manual `fmt::Debug` for `HostQuestion` ([M-4](#m-4-contract-and-error-type-mismatches-in-placementerrorlocal-envhandleagent_host_facts-agentenvsresolve-and-run_agent)). |

---

## 6. Review of Proposed Decisions & Open Questions (§11 & §12)

All ten proposed decisions (`D1`–`D10`) and the recommendations for `Q1`–`Q6` in the plan are well-reasoned and align with guru's security model:

- **Endorse `D1` / `Q1` (Refuse `EnvId::Local` even when guru itself runs inside a container):** Even inside a devcontainer, a local agent shares guru's own `$XDG_CONFIG_HOME/guru`, `$XDG_STATE_HOME/guru` trust records, and SSH control sockets to every host guru connects to, and container-detection heuristics (`/.dockerenv`, `/run/.containerenv`) are trivially spoofed on a host.
- **Endorse `D2` (No `test-util` bypass):** Because CI and verification run with `--all-features`, any `test-util` bypass would ship in `--all-features` builds. Running `pty` tests through a fake engine script tests the real `ContainerEnv` and `AcpService` code paths without weakening production invariants.
- **Endorse `D3` / `Q2`, `D6` / `Q3`, and `Q5` (Devcontainers only initially; `Refuse` engine sockets; `Ask` for `Privileged`):** An engine socket trivially starts a container mounting `/` without leaving an audit trail, whereas privileged devcontainers (such as guru's own nested-Podman devcontainer) are an explicit Dev Container workflow where `Ask` with `Refuse` as default balances usability and informed consent.
- **Endorse `D4` / `Q6` and `D5` / `Q4` (Clear SSH forwarding on all guru connections; `Refuse` shared state/config directories):** Guru's SFTP and wrapped command execution never use SSH forwarding, keeping a single hardened master per host (with a salted control-socket name per [H-4](#h-4-ssh-mux-socket-reuse-bypasses-e9-and-container-exec-by-mutable-name-allows-post-inspect-container-swap-toctou)) is far simpler and less error-prone than dual masters, and a shared guru config/state directory (or shared `$HOME` per [M-1](#m-1-ssh-probe-misses-shared-nfs-home-lacks-a-command-timeout-and-underspecifies-newline-framing-and-atomic-probe-file-helpers)) is equivalent to local code execution on the next startup.
- **On `Q7` (Recording design changes vs. `designs/completed/`):** Keeping `designs/completed/` frozen as historical 1.0 records and maintaining focused per-feature design documents in `designs/<topic>_<YYYY-MM-DD>.md` (moving them to `designs/completed/` once implemented, matching `plans/completed/` and `code_reviews/completed/`) keeps historical milestones auditable while giving new 0.2.0+ features a clear home.
