# guru: Agent Protection Plan

| | |
|---|---|
| **Status** | Draft, revised after the design review of 2026-12-31 ([§15](#15-review-of-2026-12-31)): waiting for the maintainer's decisions ([§11](#11-decisions)) and approval of the public items ([§5.11](#511-types-and-messages)) |
| **Date** | 2026-12-31, revised 2026-12-31 |
| **Feature** | AI agents run only in a devcontainer or on an SSH host, never in the local environment |
| **Revises** | Design D24, §16.2, §16.6, and §21 of the [initial design](../designs/completed/initial_design_2026-12-13.md); the agent rows of the [security review](../designs/completed/security_review_2026-12-25.md) |
| **Builds on** | Design §10.3 (SSH) and §10.4 (devcontainers); the [devcontainer detection plan](feature-devcontainer-detection_2026-12-26.md), whose phases P2 and P3 phase P5 here needs |
| **Related documents** | [AGENTS.md](../AGENTS.md), [rust-instructions.md](../rust-instructions.md), the [design review of 2026-12-31](../designs/agent-protection_2026-12-31.md) |

Today an agent runs in the environment of the project it works on (design D24): on this machine
for a local project, on the SSH host for a project there, and in the container for a project in
one. This plan changes that rule. An agent, and everything it runs, must be in a devcontainer
or on a remote system reached over SSH, and never in the local environment. The plan describes
the rule, the checks that stop it being sidestepped, what the user sees, the types and
messages, the security analysis, and the tests. It then splits the work into phases that can
each be reviewed as one pull request.

A design review of the first draft found six high, six medium, and three low problems. Each
one was checked against the code before the plan was changed, and each one held. [§15](#15-review-of-2026-12-31)
lists them and where the plan now addresses them.

---

## Table of Contents

1. [Summary](#1-summary)
2. [Requirements](#2-requirements)
3. [What Exists Today](#3-what-exists-today)
4. [User Experience](#4-user-experience)
5. [Design](#5-design)
6. [Security](#6-security)
7. [Responsiveness and Performance](#7-responsiveness-and-performance)
8. [Phases](#8-phases)
9. [Test Plan](#9-test-plan)
10. [Documentation](#10-documentation)
11. [Decisions](#11-decisions)
12. [Open Questions and Later Work](#12-open-questions-and-later-work)
13. [Requirements Traceability](#13-requirements-traceability)
14. [Risks](#14-risks)
15. [Review of 2026-12-31](#15-review-of-2026-12-31)
16. [Revision History](#16-revision-history)

---

## 1. Summary

**The rule.** guru starts an agent's process only in a devcontainer or on an SSH host. It never
starts an agent, a command an agent asks for, or an agent's sign-in in the local environment.
No configuration key, project file, command-line option, environment variable, `:` command,
or Cargo feature turns the rule off. In the same way, `StrictHostKeyChecking=yes` cannot be
configured away today.

**What stays.** Design D24 keeps its reason: an agent runs in the project's environment, with
the tab page's working directory as the project root, because an agent running elsewhere would
see the wrong file system (design §16.2). What changes is which environments may hold an
agent. To use an agent, the project must be in a devcontainer or on an SSH host.

```text
:Agent new  in a local folder      -> refused; guru offers the project's devcontainer if it has one
:Agent new  in container://...     -> runs if the container is a devcontainer that does not hand
                                      over this machine (some settings are asked about first)
:Agent new  in ssh://...           -> runs if the host is not this machine reached as the same user
                                      and does not share guru's directories or the home directory
```

**The local environment is more than `EnvId::Local`.** An agent can reach this machine without
running on it. It can do so through `ssh://localhost`, a home directory shared over NFS, a
forwarded SSH agent, or a container that mounts the user's home, guru's directories, or a socket
that starts processes here. The rule covers these routes as well, or it would protect very
little ([§3.1](#31-where-an-agent-reaches-this-machine-today)).

**Defense in depth.** No single mistake starts an agent locally:

1. **Core.** `:Agent new` refuses a local working directory before it creates anything. The
   type of an agent's environment, `AgentHost`, cannot hold the local environment.
2. **Every place that starts a process.** The ACP service gets a resolver, `env::AgentEnvs`,
   that never returns the local environment, and it checks again before every spawn. Every
   place that runs a shell job, including the handover of the terminal, refuses an agent's
   sign-in in the local environment. These checks run in release builds too.
3. **Host check.** Before the first agent runs on a connection, the environment reports what it
   is (`HostFacts`), in the session's own task. A pure assessment then refuses hosts that are
   the local environment in disguise, and asks about settings that weaken a container's
   isolation. Refusing is the default answer.
4. **What was checked is what runs.** Commands in a container name the container by the id
   that was inspected. guru's SSH connections forward nothing, and guru never attaches to a
   connection that was started without those options.

Everything else about agents stays as it is: permissions, review and reject, limits, and the
transcript.

---

## 2. Requirements

### 2.1 From the request

| ID | Requirement |
|----|-------------|
| R1 | Agents MUST run in a devcontainer or connect to a remote system over SSH. |
| R2 | Agents MUST NOT run in the local environment. |

### 2.2 What the rule must cover to hold

"Run" covers every process an agent causes. "The local environment" covers whatever gives an
agent this machine's files, credentials, or control, not only `EnvId::Local`.

| ID | Requirement |
|----|-------------|
| R3 | The commands an agent asks for (`terminal/create`) and its terminal sign-in (ACP `terminal-auth`) run where the agent runs, never locally. |
| R4 | Nothing turns the rule off: no key in the user's or a project's configuration, command-line option, environment variable, `:` command, or Cargo feature, `test-util` included. |
| R5 | The rule is enforced in more than one layer, so that one mistake in the core or in the service cannot start a local process. |
| R6 | An SSH host that is this machine, reached as the same user, counts as the local environment, and so does a host that shares guru's own directories (configuration, state, runtime) or the home directory with this machine. |
| R7 | A container counts only if it is a devcontainer. A devcontainer that gives the agent control of this machine counts as the local environment: one that mounts `/`, the home directory, any part of guru's directories, or a socket that starts processes here (a container engine, the user's D-Bus session bus, or the user's systemd). Settings that weaken isolation without handing over control run an agent only once the user confirms them for that container: privileged mode, host namespaces, added capabilities, devices, relaxed security options, sockets, credentials, and host files outside the project. |
| R8 | An agent on an SSH host cannot reach back to this machine through guru's connection: there is no SSH agent, X11, port, or tunnel forwarding. |
| R9 | A user in a local project is told how to get an agent, and is offered the project's devcontainer when it has one. |
| R16 | What guru checks is what the agent runs in. Commands go to the container whose facts were checked, not to whatever container has its name later, and over an SSH connection that guru started with the options of R8. *(Added after review H-4.)* |

### 2.3 From AGENTS.md and the design

| ID | Requirement |
|----|-------------|
| R10 | The UI never blocks. Host checks run in services and answer with messages, with a timeout on every remote request, and one session's check never holds up another session (AGENTS §9). |
| R11 | Input from outside guru, such as `inspect` output and probe output, is checked with `Result` and never with contracts. A contract on the rule's own boundaries is checked by a synchronous helper first, so that a violation panics in debug and test builds, and then repeated in the function's body, because release builds compile contracts out (AGENTS §7.1, D34). |
| R12 | A key typed for something else never answers the new questions. Refusing or cancelling is their first choice and their default (design §16.4). |
| R13 | No user data is lost. An agent's write through a bind mount never silently overrides unsaved changes in a buffer of the same file opened on this machine, and neither does a reject (AGENTS §6.1). |
| R14 | Every new parser of outside input gets a fuzz target (AGENTS §13): the probe's output, and `inspect`'s JSON, which has none today. |
| R15 | The rule and its checks are documented where users read about agents (AGENTS §14). |

### 2.4 Not in scope

- **Confining the agent inside its host** (seccomp, Landlock, network egress rules). The
  devcontainer or the SSH host is the boundary.
- **What an agent sends to its provider.** This stays an accepted risk (security review §7).
- **Devcontainers of projects on SSH hosts.** This is later work in the devcontainer plan.
- **Language servers, Git, `:grep`, and `:make`.** They are not agents and keep running where
  they run today.
- **Running an agent in an environment other than its project's.** Design D24 stays.

---

## 3. What Exists Today

| Piece | Where | What changes |
|-------|-------|--------------|
| `:Agent new` | [`core/editor/agent.rs`](../src/core/editor/agent.rs): `agent_new` | It builds `StartRequest { env: root.env, root: root.path }` from `current_dir()`, the tab page's working directory, in any environment. It will check the agent's name and the directory first, then refuse a local one |
| Working directory | [`app/mod.rs`](../src/app/mod.rs) (`EditorConfig::cwd`), [`core/editor/windows.rs`](../src/core/editor/windows.rs) (`current_dir`) | `guru container://…/f.txt` and `:e ssh://…` open a remote file without changing the working directory, which stays the local startup directory. The refusal will say so (review M-3) |
| `StartRequest`, `Session` | [`core/agent/protocol.rs`](../src/core/agent/protocol.rs), `core/editor/agent.rs` | `env: EnvId` becomes `env: AgentHost` |
| ACP service | [`acp/service.rs`](../src/acp/service.rs): `AcpService::start`, `Manager::start`, `run_agent`, `run_terminal`, `read_file`, `forward_placed` | It resolves `EnvId`s through `Arc<dyn EnvResolver>`, which [`app/mod.rs`](../src/app/mod.rs) fills with the `EnvRegistry`. `Manager::start` refuses a `Start` unless the session's agent is `Phase::Down`. It will take an `env::AgentEnvs`, and check the host inside the session's start task |
| Registry | [`app/registry.rs`](../src/app/registry.rs) | `resolve(EnvId::Local)` returns the local environment. Unchanged; the ACP service no longer sees it |
| Shell jobs | [`core/event.rs`](../src/core/event.rs) (`ShellJob`), [`app/event_loop.rs`](../src/app/event_loop.rs) (`carry_out`), [`app/jobs.rs`](../src/app/jobs.rs) (`TerminalScreen::hand_over`, `run_with_terminal`, `JobRunner::start`), [`app/dispatch.rs`](../src/app/dispatch.rs) | An agent's terminal sign-in (`start_agent_shell`) is a `ShellMode::Terminal` job. `carry_out` hands every terminal job to the screen and never to the dispatcher, which refuses terminal jobs and passes captured ones to the job runner (review H-1). Each of these places will check the job |
| Agent questions | `core/editor/agent.rs`: `drop_agent_questions`, `agent_answered` | `:Agent stop` drops only questions that answer an agent's request, and sign-ins. It will also drop the new host question (review H-5) |
| Container environment | [`env/container.rs`](../src/env/container.rs): `parse_inspect`, `verify_mounts`, `exec_prefix` | It reads mounts, user, working directory, home, the first process, and the `devcontainer.metadata` label. `verify_mounts` keeps only directory mounts it can verify through `/proc`: it drops single-file and socket mounts, and drops every mount when it cannot look at the container's first process (rootful engines, remote engines, `PidMode=host`). `exec` names the container by its name (reviews H-2, H-4). It will keep every declared mount for the host check, and name the container by its id |
| SSH environment | [`env/ssh.rs`](../src/env/ssh.rs): `control_paths`, `open`, `common_args`, `spawn_process` | The control socket is named by a hash of the id, and `open` attaches to any master already there (`Session::resume_mux`). Forwarding follows the user's `ssh_config`. Remote processes have no timeout (reviews H-4, M-1). guru will clear forwarding, salt the socket's name, and time out the probe |
| Private files | [`app/paths.rs`](../src/app/paths.rs) (`open_private_file`: append), [`persist/store.rs`](../src/persist/store.rs) (`write_private`: temporary file and rename) | Neither creates a new file exclusively, and `env` may not use `app` (layering). A new helper in `env` will (review M-1) |
| Layering test | [`tests/layering.rs`](../tests/layering.rs) | It collects paths of two or more segments, ignores glob imports, and matches forbidden prefixes (review M-5). It will gain an identifier check for `src/acp/` |
| `Environment` trait | [`env/mod.rs`](../src/env/mod.rs) | It gains `agent_host_facts`, whose default fails closed, and `EnvOp` gains `HostCheck` |
| Devcontainer pure side | [`core/devcontainer.rs`](../src/core/devcontainer.rs): `workspace_in_container` (done, devcontainer plan P1) | Used by P5 to open the agent at the right place in the container |
| Devcontainer discovery and question | Devcontainer plan P2 and P3: [`files/devcontainer.rs`](../src/files/devcontainer.rs), [`core/editor/devcontainer.rs`](../src/core/editor/devcontainer.rs) | Built after this plan was written. P5 here depends on them |
| Random tokens | [`app/askpass.rs`](../src/app/askpass.rs): `random_token` (256 bits, hex) | Moves to `env`, so that both the askpass helper and the SSH probe use it |
| Tests | `core/editor/agent_tests.rs`, `acp/tests.rs`, and an inline test in `acp/service.rs` use `EnvId::Local`; `tests/pty.rs` (`run_agent_turn`) runs the fake ACP agent locally | They move to container and SSH ids, and to a fake container engine ([§9](#9-test-plan)) |

### 3.1 Where an agent reaches this machine today

| Route | What the agent gets |
|-------|---------------------|
| An agent in a local project | Everything the user has: files, credentials, the SSH agent, and guru's own configuration and trust records |
| Its commands and its terminal sign-in | The same, because they run locally |
| `ssh://localhost`, or a host alias that leads back here | The same, under another name |
| A host that shares the home directory over NFS | Write access to `~/.bashrc`, `~/.ssh/config`, `~/.config/guru/config.toml` (agent and shell commands, mappings), and the trust records in `$XDG_STATE_HOME/guru`. Its commands then run locally at the next login or start of guru |
| A host reached with `ForwardAgent yes` | The user's SSH keys, through the forwarded agent, for any host the user can reach, this machine included |
| `RemoteForward`, `DynamicForward`, `ForwardX11`, `Tunnel` | Local ports, the X display, and network devices, from the host |
| A master that an older guru started with forwarding, still running under `ControlPersist` | The same forwarding, even after guru stops asking for it |
| A container that mounts a container engine's socket, `/run/user/{uid}/bus`, or `/run/user/{uid}/systemd` | It can start a container that mounts `/`, or start processes here through `systemd-run --user` |
| A container that mounts the home directory, guru's runtime directory, or one file in guru's directories | The user's files, the trust records or settings, and the SSH control sockets. Through those sockets it can run commands on every host guru is connected to |
| A privileged container | About the user's own access to the host (AGENTS §4.1) |
| A container replaced, under the same name, after guru inspected it | Whatever the new container has: guru runs `exec` by name today |

---

## 4. User Experience

### 4.1 Where `:Agent new` starts an agent

| Working directory of the tab page | Result |
|-----------------------------------|--------|
| On this machine | Refused at once, and nothing is created. From P5, the project's devcontainer is offered ([§4.2](#42-in-a-local-folder)) |
| On this machine, while the current buffer is a remote file | Refused at once, with how to move the tab page's working directory there ([§4.2](#42-in-a-local-folder)) |
| `container://{name}/...`, a devcontainer, no findings | The agent starts, as today |
| `container://{name}/...`, a devcontainer, only "ask" findings | One question, then the agent starts or the session fails ([§4.5](#45-in-a-devcontainer)) |
| `container://{name}/...`, a devcontainer with a "refuse" finding, or a container that is not a devcontainer | The session fails, and the transcript names each reason |
| `ssh://{host}/...`, not this machine and no shared directory | The agent starts, as today, over a connection that forwards nothing |
| `ssh://{host}/...`, this machine as the same user, or a shared directory | The session fails, and the transcript says why |
| Unknown (the check could not run, or timed out) | The session fails with the reason: the check fails closed |

`:Agent new` checks the agent's name and that the working directory is known before anything
else, so a mistyped name is reported at once in every case. `:Agent restart` and
`:Agent toggle` follow the same rules, because they start agents through the same path.
Sessions that already run are not affected by a later change of facts. The facts are taken
again when a connection is made again.

### 4.2 In a local folder

**P1 to P4.** `:Agent new` (and `<Leader>an`, and `:Agent toggle` with no session) shows an
error and creates no session, transcript, or pane:

```text
guru: agents run only in a devcontainer or on an SSH host: open the project with :Container up or :Remote ssh
```

When the current buffer is a remote file, the working directory is still what decides (design
D24), so the message says why the agent cannot start and how to move the tab page there:

```text
guru: the working directory is local (/home/me); :tcd container://app/workspaces/app runs agents in container://app
```

The suggested directory is the current buffer's directory, shown with `make_visible`.

**From P5.** When the project has a devcontainer configuration, found by the devcontainer
plan's discovery from the working directory, guru asks instead:

```text
Agents run only in a devcontainer or on an SSH host. /home/me/src/app has a devcontainer
configuration: .devcontainer/devcontainer.json ("Rust")
[C]ancel, (S)tart devcontainer and run claude there:
```

| Key | Action |
|-----|--------|
| `c`, `<Esc>`, `<CR>`, `CTRL-C` | Closes the question. Nothing starts |
| `s` | Runs the devcontainer plan's steps 1 to 4 (§4.3 there): pick a configuration, the trust gate, `devcontainer up`, and opening a tab page at the matching place in the container (`workspace_in_container`). Once that tab page has connected, the agent starts in it. If the start fails or is refused, the devcontainer plan's messages appear, and no agent starts |

The question is shown only under the devcontainer plan's rule (§5.6.1 there): Normal mode, no
view open, no keys pending, and no other question waiting. If the user typed anything while
discovery ran, guru shows a message instead: `guru: agents run only in a devcontainer or on an
SSH host; :Container up starts the devcontainer of {root}`. With no configuration, or if
discovery fails, the P1 message is shown. Every part of the question that comes from outside
guru goes through `make_visible`.

### 4.3 In a container that is not a devcontainer

The session fails (pending [D3](#11-decisions)):

```text
container://build-env was not started by the Dev Containers CLI: agents run only in a devcontainer or on an SSH host
```

### 4.4 On an SSH host

The first agent on a connection waits for one probe round trip ([§5.6](#56-ssh-hosts)), at most
15 seconds, while the header shows `starting`. A refused host fails the session with one of
these messages:

```text
ssh://localhost is this machine reached as you, or shares guru's private directory (/run/user/1000/guru/ssh): agents do not run in the local environment
ssh://build-01 shares your home directory with this machine (/home/me): an agent there could change your files and guru's settings
ssh://build-01 shares guru's state directory with this machine (/home/me/.local/state/guru): an agent there could change guru's settings and trust records
could not check whether ssh://build-01 is this machine: the check timed out
```

guru's SSH connections no longer forward the SSH agent, X11, ports, or tunnels, whatever
`ssh_config` says ([D4](#11-decisions)). This applies to every connection, so `:!` and `:shell`
on a host also lose a forwarded agent. The help says how to give the host its own keys. After
an upgrade, guru opens new connections instead of using masters that an older guru left
running ([D12](#11-decisions)).

### 4.5 In a devcontainer

**Refused.** The session fails. The message area shows one line, and the transcript lists each
finding:

```text
guru: container://app-dev gives the agent control of this machine (see the agent transcript)
```

```text
container://app-dev gives the agent control of this machine:
  - it mounts /home/me (your home directory) at /home/me
  - it mounts /run/user/1000/podman/podman.sock (a container engine's socket)
agents do not run where they can reach this machine
```

**Asked.** The transcript first lists every finding. Then one question is queued with the
agent's other questions. Like them, it waits for Normal mode with no keys pending (design
§16.4):

```text
container://guru-dev weakens its isolation from this machine:
  - it is privileged
  - it shares the host's network
An agent there may reach this machine with your access.
[R]efuse, (S)tart anyway:
```

The question lists the findings by risk: privileged mode, host namespaces, relaxed
confinement, devices, capabilities, credentials and sockets, host paths guru could not
resolve, and then other host files. It shows at most eight, and fewer on a short screen, so
that the container's name and the choice line always fit, followed by
`… and {n} more (see the agent transcript)`.

| Key | Action |
|-----|--------|
| `r`, `<Esc>`, `<CR>`, `CTRL-C` | The session fails with `refused: container://guru-dev weakens its isolation` |
| `s` | The agent starts. guru remembers the answer for this container, by its id, until guru exits. A container made again under the same name has a new id, so guru asks again. A finding that was not on the list asks again |

`:Agent stop` and `:Agent restart` while the question waits remove it.

### 4.6 Configuration

There are no new keys. `[agents.<name>]` keeps its keys, and stays out of project files. The
presets' install hints change from "where the project is" to "in the devcontainer or on the
SSH host". There is no key that allows local agents. An attempt such as `[agents] local = true`
is already an unknown key and reported as one; a test pins this ([§9](#9-test-plan)).

### 4.7 Messages

Every message that goes to the message area is one line. Lists go to the transcript (review
L-2).

| When | Kind | Where | Text |
|------|------|-------|------|
| `:Agent new` locally (P1–P4, or with no configuration) | error | message area | `guru: agents run only in a devcontainer or on an SSH host: open the project with :Container up or :Remote ssh` |
| `:Agent new` locally while the current buffer is remote | error | message area | `guru: the working directory is local ({cwd}); :tcd {buffer dir} runs agents in {buffer env}` |
| P5 offer, but the user has typed | info | message area | `guru: agents run only in a devcontainer or on an SSH host; :Container up starts the devcontainer of {root}` |
| Not a devcontainer | session fails | transcript, and its line in the message area | `container://{name} was not started by the Dev Containers CLI: agents run only in a devcontainer or on an SSH host` |
| Same machine over SSH | session fails | the same | `ssh://{host} is this machine reached as you, or shares guru's private directory ({path}): agents do not run in the local environment` |
| Shared home directory | session fails | the same | `ssh://{host} shares your home directory with this machine ({path}): an agent there could change your files and guru's settings` |
| Shared guru directory | session fails | the same | `ssh://{host} shares guru's {kind} directory with this machine ({path}): an agent there could change guru's settings and trust records` |
| Refused findings | session fails | message area: one line; transcript: the list | `guru: container://{name} gives the agent control of this machine (see the agent transcript)` |
| Asked findings | question | message area | [§4.5](#45-in-a-devcontainer) |
| User refused | session fails | transcript, and its line in the message area | `refused: {host} weakens its isolation` |
| Check failed | session fails | the same | `could not check whether {host} is this machine: {reason}` or `could not check how container://{name} is isolated: {reason}` |
| A guard below the core caught a local environment (a bug) | session fails, violation logged | the same | `the agent's environment is not available` |

---

## 5. Design

### 5.1 Overview

```text
 Editor core                         ACP service                           Environment
 -----------                         -----------                           -----------
 :Agent new
   agent name known? cwd known?
   AgentHost::try_from(cwd env)
     Local -> error, nothing created         (E1)
   AgentCommand::Start{AgentHost,  -----> Manager::start: Phase::Checking,
     acknowledged: Option<Acknowledged>}   kill token, spawn the session's task:
                                             AgentEnvs::resolve(&host)        (E2, E3)
                                             env.agent_host_facts(&local) ---> connect; inspect or probe
                                             <-------------------------------- HostFacts (only Ok
                                                                               is cached)
                                             placement::assess(..)            (E4)
                                               Refused -> Internal::SpawnFailed
                                               Ask     -> Internal::HostQuestion
                                               Allowed -> run_agent: spawn    (E5)
                                           Internal::HostQuestion: Phase::Down,
   <--------------------------------------  AgentEvent::HostQuestion
   Question::Host; "Start anyway" -> Start{acknowledged} again
 terminal/create, allowed ---------> run_terminal through AgentEnvs       (E6)
 terminal sign-in -> Effect::RunShell{origin: AgentSignIn(host)}
   check_shell_job in carry_out (before the terminal is handed over),
   run_with_terminal, and the dispatcher                                   (E7)
 tests/layering.rs: src/acp/ names no way to the local environment         (E8)
 ssh: ForwardAgent=no, ForwardX11=no, ForwardX11Trusted=no, Tunnel=no,
      ClearAllForwardings=yes; salted control socket names                 (E9)
 container commands name the inspected id                                  (E10)
```

The core decides what the user sees, and it asks the questions. The service enforces the rule
just before each spawn, so a bug in the core cannot start a local agent. The environment
reports facts, and a pure function in the core turns them into a decision, so that the
decision can be tested on its own.

### 5.2 `AgentHost`

`AgentHost` is a newtype in a new module, `core::agent::placement`. It holds an `EnvId` that
is an SSH host or a container:

- `TryFrom<EnvId>` fails with `PlacementError::Local` for `EnvId::Local`. The working directory
  is the user's input, so this is a `Result` and not a contract.
- There is no `Default` (`EnvId`'s default is `Local`) and no other constructor.
- `as_env_id()` borrows the id for resolving and for locations. `Display` shows the id as
  `ssh://…` or `container://…`.

`StartRequest.env`, the core's `Session.env`, and the service's `Agent.env` become
`AgentHost`, and an agent's sign-in job carries `ShellOrigin::AgentSignIn(AgentHost)`. Code
that needs an `EnvId`, such as locations of agent writes and the clean-start check, uses
`as_env_id()`. Code that could start a process from an `AgentHost` cannot be given the local
environment without a conversion that fails.

### 5.3 Enforcement points

| # | Where | Check | On failure |
|---|-------|-------|------------|
| E1 | `Editor::agent_new` | After the agent's name and the working directory are known: `AgentHost::try_from(root.env)` | Error message ([§4.2](#42-in-a-local-folder)). No session number, buffer, pane, or effect |
| E2 | Types | `StartRequest.env: AgentHost`; `ShellOrigin::AgentSignIn(AgentHost)` | Does not compile |
| E3 | `env::AgentEnvs::resolve(&AgentHost)` | Resolves through the registry, then calls `check_agent_env(&handle)`, a synchronous helper with `requires(!env.id().is_local())`, and then repeats the check in its body | Panics in debug and test builds. In release builds: `None`, `core::violation::report`, and the start fails with "the agent's environment is not available" |
| E4 | The session's start task | `placement::assess(&facts, &local, acknowledged)` | `Internal::SpawnFailed`, or `Internal::HostQuestion` ([§5.8](#58-the-question-and-acknowledgements)) |
| E5 | `run_agent`, before `spawn` | `check_agent_env(&env)` and the same check in the body (no contract attribute on the `async fn`) | As E3; `SpawnFailed` |
| E6 | `run_terminal`, `read_file`, `forward_placed` | Go through `AgentEnvs`, like the agent | The request fails with "the environment is not available" |
| E7 | `core::event::check_shell_job(&ShellJob)`, called in `event_loop::carry_out` **before** `screen.run_in_terminal` (so a refused job never releases the terminal), in `jobs::run_with_terminal`, and in `Dispatcher::dispatch` before `JobRunner::start` | A job with `origin: ShellOrigin::AgentSignIn(host)` must run in `host`'s environment, which is never local | Panics in debug and test builds. In release builds: the job ends with `ShellDone(Err(..))`, which fails the sign-in, and the violation is logged |
| E8 | [`tests/layering.rs`](../tests/layering.rs), identifier check for `src/acp/` | No identifier `LocalEnv`, `EnvRegistry`, or `EnvResolver`; no path ending in `EnvId::Local` or `EnvId::default`; no glob import from `crate::env` or of `EnvId`'s variants. It covers tests too | The test fails |
| E9 | `env/ssh.rs`: `common_args` and `control_paths` | Every `ssh` guru runs (the master, `-t` clients, `-O` controls) gets `-o ForwardAgent=no -o ForwardX11=no -o ForwardX11Trusted=no -o Tunnel=no -o ClearAllForwardings=yes`. The control socket's name hashes a hardening tag with the id, so guru never attaches to a master started without these options ([§5.6](#56-ssh-hosts)) | Not applicable. Unit and real-program tests check it ([§9](#9-test-plan)) |
| E10 | `env/container.rs`: every `exec` after `inspect` | Names the container by the `Id` that `inspect` reported, not by its name | A container made again under the name is not found; the environment disconnects, and the next use inspects again |

The ACP service needs no local environment for anything. Agents' files, commands, and
sign-ins are all in the session's environment, so E3 takes nothing away from it.

E8 is a tripwire, not the enforcement. A scanner cannot see every way to the local
environment, for example `"local".parse::<EnvId>()`. The runtime checks E3, E5, and E7 are
what enforce the rule, and E8 catches the ordinary ways of writing the mistake.

`AgentEnvs` lives in `env` (`env/agent.rs`), not in `acp`. The app builds it from the registry
and hands it to `AcpService::start`, so that `src/acp/` never needs to name a general
resolver.

### 5.4 Host facts and the assessment

The environment gathers raw facts: `Environment::agent_host_facts`, on the service side. A
pure function in the core decides: `placement::assess`.

```rust
/// What an environment reports about itself before an agent runs there.
pub enum HostFacts {
    /// The machine guru runs on.
    Local,
    /// An SSH host, with the probes of guru's directories and the home directory (§5.6).
    Ssh(SshFacts),
    /// A container, from `inspect` and this machine's view of its mounts (§5.7).
    Container(ContainerFacts),
}
```

- **Default.** The trait's default implementation returns an error, of operation
  `EnvOp::HostCheck` ("check agent host"). An environment that has not implemented the method
  can therefore never hold an agent ([D7](#11-decisions)). `LocalEnv` returns
  `HostFacts::Local`, which `assess` always refuses: a third layer under E1 and E3.
- **The facade.** `EnvHandle::agent_host_facts` checks that the facts agree with the
  environment's id: `Local` for the local id, `Ssh` for an SSH id, and `Container` for a
  container id. It calls a synchronous `requires` helper first, then repeats the check in its
  body, where a mismatch is reported with `violation::report` and becomes an error. The shared
  conformance suite (`src/testing/conformance.rs`) checks every environment for this.
- **Where it runs.** Facts are gathered, and assessed, inside the session's start task, never
  on the ACP manager's loop. The task is cancelled with the session's kill token, so
  `:Agent stop` ends a check that waits for a connection or a question of `ssh`'s
  ([§5.8](#58-the-question-and-acknowledgements)).
- **Caching.** Each environment keeps the facts of its current connection behind an
  asynchronous once-cell, so that sessions starting together share one check. Only success is
  kept: an error or a timeout is checked again next time. When a connection is made again, it
  may lead somewhere else (DNS, a container made again), so the facts are gathered again.
- **Local paths.** The app gives the service `LocalDirs`, which it builds once at startup
  through `EnvLookup` and resolves as [§5.7](#57-container-findings) describes. They hold the
  home directory; guru's configuration, state, runtime, and cache directories; the private
  `run` directory that holds the askpass socket and the SSH control sockets, and the control
  directory itself; `$SSH_AUTH_SOCK`; and the sockets that start processes here.
- **The assessment.** `assess(&HostFacts, &LocalDirs, Option<&Acknowledged>) -> Assessment`
  returns `Allowed`, `Ask(Vec<Finding>)`, or `Refused(PlacementError)`. A refusing finding
  always wins. Asking findings are allowed only if every one of them was acknowledged for this
  container's id.

### 5.5 Devcontainer recognition

A container is a devcontainer when it carries a label that the Dev Containers CLI sets on the
containers it creates: `devcontainer.local_folder` or `devcontainer.config_file`. VS Code sets
the same labels. `ContainerSummary.local_folder` already reads the first one from `ps`, and
`parse_inspect` will read both. `devcontainer.metadata` alone does not count, because it is a
label of the image, which every container made from it inherits.

Labels do not prove anything: anyone who can use the engine can set them. They record what the
user meant, and the request names devcontainers. The isolation findings are what protect
([§5.7](#57-container-findings)). Because a label can claim any folder,
`devcontainer.local_folder` names the project only under the rules of §5.7.

### 5.6 SSH hosts

**No forwarding (E9).** guru reads files over SFTP and runs processes over the multiplexed
connection, so it never needs forwarding. Clearing it everywhere is simpler than a second,
hardened master for agents, and it keeps one connection per host ([D4](#11-decisions)).
Options on the command line come before every configuration file, so `ssh_config` cannot turn
forwarding back on for a master guru starts.

**Never an older master (E9).** A master's forwarding is set when it starts. Attaching to it
later (`Session::resume_mux`) cannot remove it, and `open` attaches to any master already at
the control path. `control_paths` therefore hashes a hardening tag before the id
(`blake3("guru-ssh-2\0" + id)`). The name keeps its form, `c-` and 16 hex digits, so the
socket-path budget of `remote_setup` stays exact. Masters started by guru 0.1.2, under the old
names, are never used, and exit on their own after `ControlPersist`. The tag changes whenever
the master's hardening options change ([D12](#11-decisions)). The control directory is private
(0700, owned by the user), so no other user can place a master there.

**Probes.** Before the first agent on a connection, guru checks whether the host shares this
machine's private directories:

1. guru makes a new, distinct 256-bit token (`random_token`) for each directory below. It
   writes each token, with no line break, to a new file `.guru-probe-{random}` in that
   directory, through a new helper in `env` (`env/probe.rs`, using `rustix`):
   - it opens the directory with `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, and
     checks that it belongs to the user guru runs as;
   - it creates the file with `openat` and `O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW |
     O_CLOEXEC`, mode 0600;
   - a guard removes the file with `unlinkat` when the probe ends, whatever the outcome.

   | Directory | A match means |
   |-----------|---------------|
   | The SSH control directory | The same machine as the same user (or a shared home, when the directory is under it). The host could use guru's connections to every other host |
   | The home directory | A shared home: the host can change the user's files, and guru's settings once they exist. Skipped only when `$HOME` is unset or not writable by guru, in which case a host sharing it could not write it as this user either |
   | The state directory | Shared trust records and approved configurations |
   | The configuration directory, if it exists | Shared settings |

2. guru runs one command on the host through the POSIX wrapper:
   `for f; do cat -- "$f" 2>/dev/null; printf '\n'; done`, with the paths as positional
   parameters. They are never part of the script text (design §10.3). Output is limited to
   `(64 + 1) × 4` bytes, and the command to 15 seconds (`tokio::time::timeout`); on timeout,
   guru kills the remote process.
3. `parse_probe_output` (pure, fuzzed) splits the output into exactly one line per path and
   compares each line with its own token. Because the tokens are written without a line
   break, a match prints the token and the line break that `printf` adds, and a missing file
   prints an empty line. Output that is too long, has the wrong number of lines, or is not
   UTF-8 is an error. Errors never carry the output or a token, and tokens are never logged.

| Probe outcome | Assessment |
|---------------|------------|
| Control directory matched | Refused: `PlacementError::SameMachine` |
| Home, state, or configuration directory matched | Refused: `PlacementError::SharedDirectory` |
| A probe file could not be made, the command failed to run or timed out, the output was malformed, or a local path is not UTF-8 (remote paths must be, design §10.1) | Refused: `PlacementError::Unchecked`. The check fails closed, and nothing is cached |
| Nothing matched | Allowed |

**Cleanup.** At startup the app removes `.guru-probe-*` files left by a crash from these
directories. It removes only regular files that belong to the user and are more than an hour
old, with `unlinkat` and without following links. A younger file may belong to the probe of
another guru running now, and removing it would make that probe miss a match.

The probes find directories that the host sees **at the same path** as this machine. A home
directory that is mounted under another path on the host is not found. This is documented as
an accepted risk ([§6.2](#62-what-remains)). The same machine reached as **another** user is
not matched: the probe files are 0600. That is the legitimate pattern of a dedicated, less
privileged agent account, and the help describes it.

### 5.7 Container findings

**Every declared mount (review H-2).** `verify_mounts` stays as it is, for what it is for: the
fast host-path reads and writes, and P6's mapping. It drops single-file mounts, socket mounts,
and every mount it cannot verify, so the host check must not use its result. `Inspected` gains
a second list, `declared`, made by `parse_inspect` before `verify_mounts` runs:

- every `bind` mount, with its source, destination, and whether it is writable;
- every `volume` mount, with its name. When facts are gathered, guru runs `volume inspect` on
  each named volume. A volume of the `local` driver whose options bind a host directory
  (`bind` or `rbind` in `type`, as Podman writes it, or in `o`, as Docker does, and `device`
  names the directory) counts as a bind mount of that directory, because it is one. So does
  a `local` volume whose `device` is a disk or an image file of this machine. A `tmpfs`
  volume, and one in the engine's own storage, do not count. A `local` volume of a network
  share (`device` not a path here, or `addr=` in `o`) makes the check fail closed, because
  the share may be served from this machine (code review H-3).

For the host check, a missing `Mounts` key, or one that is neither an array nor `null`, is an
error. So is a `bind` entry without a string `Source` and `Destination`. Both make the check
fail closed. Ordinary file access keeps working as today.

**Naming the container by its id (E10, review H-4).** `parse_inspect` reads `Id`, which must
be 64 lowercase hex digits, or the connection fails. Every `exec` after that (`spawn_process`,
`checked`, `read_inside`, `terminal_command`, and the kill of a process) names the id. If the
container was made again under the same name, the engine finds no container with the old id.
guru maps that error to a lost connection, and the next use inspects the new container, with
new facts and a new id.

**Resolving paths on this machine (review H-3).** One function, `env::hostpath::resolve_near`,
resolves every path the check compares: `LocalDirs`, the project folder, each mount's source,
and each socket path. It resolves one component at a time, as the kernel does when it opens
the path, replacing each symbolic link by where it leads, also when that does not exist yet
(code review H-1), and appends components that do not exist as they are. Paths that do not exist yet,
such as `~/.cache/guru` or an inactive `/var/run/docker.sock` where `/var/run` is a link, are
then compared in the same form as mount sources, also on systems where `/home` is a link. A
mount source that cannot be resolved (`EACCES`, a loop of links) keeps its normalized form, is
compared in that form, and adds an `Unresolved` finding. It is never dropped. This runs in
`spawn_blocking`, as `verify_mounts` does.

`overlaps(a, b)` below means that `a` is `b`, or lies inside it, or contains it.

**The project folder.** `devcontainer.local_folder` names the project only if, once resolved:

- it is not `/`, the home directory, or a directory that contains the home directory or one of
  guru's directories (the devcontainer plan's rule D7, R12), and
- the container bind-mounts exactly that folder.

Otherwise the container has no project folder, and every host mount counts as outside it. A
label that claims `/home/me` while the container mounts `/home/me/src/app` and `/home/me/.ssh`
therefore asks about both.

**Host-control sockets.** These paths start processes on this machine or reach the container
engine:

- `/run/user/{euid}/podman/podman.sock`, `/run/podman/podman.sock`, `/run/user/{euid}/docker.sock`,
  `/var/run/docker.sock`, `/run/docker.sock`, and `/run/containerd/containerd.sock`;
- `/run/user/{euid}/bus` (the user's D-Bus session bus, which reaches `systemd-run --user`) and
  `/run/user/{euid}/systemd`;
- the same names under `$XDG_RUNTIME_DIR` when it is set, and the Unix paths in `$DOCKER_HOST`
  and `$CONTAINER_HOST`.

The `/run/user/{euid}` forms are always on the list, because rootless engines listen there
even when `XDG_RUNTIME_DIR` is unset.

**Findings.**

| Finding | Tier | Facts |
|---------|------|-------|
| `MountsRootOrHome`: a source that is `/`, the home directory, or a directory that contains it | Refuse | Declared mounts, resolved |
| `MountsGuruDir`: a source that overlaps one of guru's directories in either direction: configuration, state, runtime, cache, the private `run` directory, or the SSH control directory. One file inside them, such as `config.toml`, a trust record, or a control socket, counts | Refuse | The same |
| `MountsHostControl`: a source that overlaps a host-control socket, or the directory `/run/user/{euid}/systemd` that holds the manager's sockets, in either direction (code review H-2) | Refuse (pending [Q5](#12-open-questions-and-later-work)) | The same |
| `Privileged` | Ask (pending [Q3](#12-open-questions-and-later-work)) | `HostConfig.Privileged` |
| `HostNamespace`: the host's process, network, or IPC namespace | Ask | `PidMode`, `NetworkMode`, `IpcMode` equal to `host`, or starting with `ns:` (a namespace path) |
| `Unconfined`: relaxed confinement | Ask | `SecurityOpt` entries, split at the first `=` or `:`: `seccomp` `unconfined`, `apparmor` `unconfined`, `label` `disable`, `systempaths` `unconfined`, and any `unmask` |
| `Devices`: host devices | Ask | `Devices` not empty |
| `CapAdd`: added capabilities | Ask | `CapAdd` not empty |
| `Credentials`: a source that overlaps `~/.ssh` or `$SSH_AUTH_SOCK`, even inside the project | Ask | Declared mounts |
| `Socket`: any mounted source that is a Unix socket and is not already refused, even inside the project | Ask | Declared mounts (`HostMount.socket`) |
| `Unresolved`: a source guru could not resolve | Ask | Declared mounts |
| `HostFiles`: any other host source outside the project folder | Ask | Declared mounts. Volumes count only as described above |

**`HostConfig` dialects (review L-1).** A missing, `null`, or non-object `HostConfig` makes the
check fail closed. Inside it, a missing key and a `null` array both mean "not set", because
Podman and Docker write both. A key that is present with another JSON type makes the check
fail closed. `CgroupnsMode` is not a finding: sharing the host's cgroup namespace shows
information but gives no control, and Docker on cgroup v1 uses it by default, so it would ask
about almost every container there.

Mount sources are compared with this machine's paths even when guru cannot verify the mounts:
remote engines, engines in a virtual machine, and rootful engines. The comparison can then
refuse a container that is in fact safe, but it never lets an unsafe one through. The message
says what matched, so the user can see why.

### 5.8 The question and acknowledgements

**In the service (review H-5).**

1. `Manager::start` accepts a `Start` only when the session's agent is down, as today. It
   records the agent in a new phase, `Phase::Checking`, with its kill token, and starts the
   session's task.
2. The task resolves the host (E3), gathers the facts, and assesses them with the
   acknowledgement the `Start` carried. It then spawns (`Allowed`), or reports
   `Internal::SpawnFailed` (`Refused`), or reports `Internal::HostQuestion` (`Ask`).
3. For `Internal::HostQuestion` of the current generation, and only if the agent is not being
   stopped, the manager sets the agent to `Phase::Down` and emits
   `AgentEvent::HostQuestion { session, host, container_id, findings }`. Because the agent is
   down, the `Start` that follows "Start anyway" is accepted.
4. `:Agent stop` during the check cancels the task through the kill token. The session ends as
   a stopped one does today.

**In the core.**

- On `HostQuestion`, if the session still exists and is `Starting`, the core writes every
  finding to the transcript, records `host_containers[host] = container_id`, and queues
  `Question::Host`. It is asked one at a time with the other agent questions, in Normal mode
  with no keys pending, so no typed key answers it (R12).
- `drop_agent_questions`, which `:Agent stop` and `:Agent restart` call, also drops
  `Question::Host` (and `Question::SignIn`) from the queue and from the prompt on screen. There
  is no agent request to answer for them.
- `agent_answered` ignores an answer to `Question::Host` unless the session still exists and
  is `Starting`.
  - **Refuse** (`<Esc>`, `<CR>`, `CTRL-C`, `r`): no process exists to report the failure, so
    the core sets the session to `Failed("refused: …")`. It writes the note to the
    transcript, shows the one-line error, and refreshes the header.
  - **Start anyway**: the core records `acknowledged[container_id] = findings` and sends
    `AgentCommand::Start` again with `Acknowledged { container_id, findings }`.

**Acknowledgements are tied to the container's id (review H-6).** A later `:Agent new` or
`:Agent restart` on the same host sends the acknowledgement remembered for the container id it
last saw there (`host_containers`). `assess` uses an acknowledgement only if its
`container_id` equals the id in the facts. A container made again under the same name has a
new id, so the old acknowledgement is ignored and guru asks again, with the new id. A refusing
finding can never be acknowledged: `assess` ignores acknowledgements for that tier, and a
contract states this ([§5.12](#512-contracts)).

### 5.9 From a local project to its devcontainer (P5)

This phase reuses the devcontainer plan (review M-6):

1. `agent_new` checks the agent's name and that the working directory is known first, as for
   every `:Agent new`. Only then, for a local working directory, does it send
   `Effect::FindDevcontainer` (devcontainer plan P2), recording `Pending::Agent { name }`.
2. If no configuration is found, or discovery fails, or the file service is too busy to take
   the request (the app answers with an error, as in the devcontainer plan), guru clears
   `Pending::Agent` and shows the P1 error.
3. If one is found, guru asks the question of [§4.2](#42-in-a-local-folder), under the
   devcontainer plan's rule for when a question may appear (§5.6.1 there). If the user typed
   anything while discovery ran, guru clears `Pending::Agent` and shows the message instead.
4. "Start" runs the devcontainer plan's flow (§4.3 there, with trust first). The trust question
   matters here as well: `devcontainer up` runs `initializeCommand` on this machine. That is
   the project's code and not the agent's, and it is gated as it is today. If `:Container up`
   is already running, or the start fails, or trust is refused, guru clears `Pending::Agent`.
5. When the new tab page has connected, guru calls `agent_new(Some(&name))` directly. It never
   formats a `:` command, because an agent's name comes from a TOML key and may hold spaces or
   `|`. The agent then passes E1, because the working directory is the container's, and the
   rest of the checks.

### 5.10 Buffers on both sides of a bind mount (P6)

After P5, a user can have `src/lib.rs` open twice: as `/home/me/src/app/src/lib.rs` (local
buffer `H`) in the first tab page, and as `container://app/workspaces/app/src/lib.rs` (container
buffer `P`) in the agent's tab page. The checks of design §16.5 look only at buffers in the
session's environment. P6 extends them across the mount (review M-2):

- **The mapping.** `EnvInfo` (sent with `EnvState::Connected`) gains `mounts: Vec<MountMap>`,
  the **verified** bind mounts as pairs of a local path and a container path, and
  `mount_points: Vec<EnvPath>`, every point in the container that something is mounted on. A
  pure helper maps a container path to a local one through the longest mount that covers it,
  and refuses when a more specific mount point lies between them, for a file or directory
  mounted over part of the project. This is the same rule `ContainerEnv::host_path` uses.
  Unverified mounts are left out, because their host paths may not be this machine's.
- **Clean start.** The check before a prompt also counts local buffers under the mapped
  project root.
- **Writes.** Before an agent's write to `P`, guru maps `P` to `H`. If `H` has unsaved changes,
  guru asks the existing "which version to keep" question. When the user keeps the agent's
  version, or `H` had no unsaved changes, guru puts the agent's text into `H` as one
  undoable change and marks it as matching the saved file once the last save of `P` is
  done, so the file watcher raises no W11 or W12 question. Until then, or if the save fails,
  that text is the agent's (code review M-1).
- **Commands and deletions.** When an agent's command ends, the local buffers of files in the
  container's mounts are checked as well. Deleting a file that a rejected turn created
  removes `H` too.
- **Reject.** `agent_restore_file` also checks `H` for changes made after the turn, and asks
  the existing `Question::RestoreChanged` before it writes under them.
- **Reads and attachments.** When an agent reads `P` and no buffer holds it, guru serves `H`'s
  text if `H` is open. `:Agent add` on `H`, when `H` maps into the session's container, sends
  the container path. A local file that does not map is sent as text with its name, never as a
  link the agent cannot follow.

### 5.11 Types and messages

New public items, all needing approval (AGENTS §5.2), in `core::agent::placement` unless noted:

```rust
/// An environment that may hold an agent: an SSH host or a container, never the local machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentHost(EnvId);
impl TryFrom<EnvId> for AgentHost { type Error = PlacementError; /* Local -> Err(Local) */ }
impl AgentHost { pub fn as_env_id(&self) -> &EnvId; }
impl fmt::Display for AgentHost { /* ssh://… or container://… */ }

/// What an environment reports before an agent runs there (§5.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFacts { Local, Ssh(SshFacts), Container(ContainerFacts) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshFacts {
    pub control_dir: Probe,
    pub home: Option<Probe>,        // None when skipped (§5.6)
    pub state_dir: Probe,
    pub config_dir: Option<Probe>,  // None when it does not exist
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe { Matched, NotMatched }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerFacts {
    pub id: String,                  // inspect's Id, 64 hex digits
    pub name: ContainerName,
    pub devcontainer: bool,
    pub project: Option<PathBuf>,    // devcontainer.local_folder, resolved, before §5.7's rules
    pub isolation: Isolation,        // the HostConfig settings of §5.7
    pub mounts: Vec<HostMount>,      // every declared mount, resolved on this machine
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostMount {
    pub source: PathBuf,             // resolved, or normalized when `resolved` is false
    pub resolved: bool,
    pub socket: bool,
    pub destination: EnvPath,
    pub writable: bool,
}

/// One reason a container is refused or asked about (§5.7).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Finding {
    MountsRootOrHome { source: PathBuf, destination: EnvPath },
    MountsGuruDir { source: PathBuf, destination: EnvPath, dir: GuruDir },
    MountsHostControl { source: PathBuf, destination: EnvPath },
    Privileged,
    HostNamespace(Namespace),
    Unconfined(String),
    Devices,
    CapAdd(Vec<String>),
    Credentials { source: PathBuf, destination: EnvPath },
    Socket { source: PathBuf, destination: EnvPath },
    Unresolved { source: PathBuf, destination: EnvPath },
    HostFiles { source: PathBuf, destination: EnvPath },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuruDir { Config, State, Runtime, Cache, Run, Control, Home }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier { Ask, Refuse }
impl Finding {
    pub fn tier(&self) -> Tier;
    /// The order of §4.5: the riskiest first.
    pub fn rank(&self) -> u8;
}

/// An answer of "Start anyway", tied to the container it was given for (§5.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acknowledged { pub container_id: String, pub findings: Vec<Finding> }

/// guru's directories on this machine, the home directory, and the host-control sockets (§5.4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalDirs { /* home, config, state, runtime, cache, run, control, ssh_auth_sock,
                          host_control: Vec<PathBuf> — all resolved by resolve_near */ }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assessment { Allowed, Ask(Vec<Finding>), Refused(PlacementError) }

pub fn assess(facts: &HostFacts, local: &LocalDirs, acknowledged: Option<&Acknowledged>)
    -> Assessment;
pub fn parse_probe_output(output: &[u8], probes: usize) -> Result<Vec<String>, ProbeError>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlacementError { /* §5.13 */ }
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError { /* §5.13 */ }
```

In `env`:

```rust
/// The environments agents may use: resolves an `AgentHost`, never the local machine (E3).
#[derive(Debug, Clone)]
pub struct AgentEnvs { /* Arc<dyn EnvResolver> */ }
impl AgentEnvs {
    pub fn new(resolver: Arc<dyn EnvResolver>) -> Self;
    pub fn resolve(&self, host: &AgentHost) -> Option<EnvHandle>;
}
```

Changed public items:

| Item | Change |
|------|--------|
| `core::agent::protocol::StartRequest` | `env: EnvId` becomes `env: AgentHost`. It gains `acknowledged: Option<Acknowledged>` |
| `core::agent::protocol::AgentEvent` | It gains `HostQuestion { session, host: AgentHost, container_id: String, findings: Vec<Finding> }`. Its hand-written `session()` and `Debug` cover the new variant; `Debug` shows the host and the number of findings |
| `core::event::ShellJob` | It gains `origin: ShellOrigin`, with `ShellOrigin::User` and `ShellOrigin::AgentSignIn(AgentHost)`. `core::event::check_shell_job(&ShellJob) -> Result<(), String>` is new (E7) |
| `env::Environment` | It gains `fn agent_host_facts<'a>(&'a self, local: &'a LocalDirs) -> BoxFuture<'a, Result<HostFacts, EnvError>>`, with the fail-closed default. It is implemented for `LocalEnv`, `SshEnv`, `ContainerEnv`, and `MemoryEnv` (`MemoryEnv::set_host_facts`) |
| `env::EnvHandle` | It gains `agent_host_facts`, with the checks of [§5.4](#54-host-facts-and-the-assessment) |
| `env::EnvOp` | It gains `HostCheck`, shown as "check agent host" |
| `acp::AcpService::start` | It takes `AgentEnvs` and `LocalDirs` instead of `Arc<dyn EnvResolver>` |
| `core::remote::EnvInfo` (P6) | It gains `mounts: Vec<MountMap>` and `mount_points: Vec<EnvPath>` |

The crate is at 0.1.2 (`Cargo.toml`). These changes break the public API, so the release that
carries them is 0.2.0.

### 5.12 Contracts

Each boundary below follows the pattern of `EnvHandle::spawn`: a synchronous helper carries the
contract and is called first, so that a violation panics in debug and test builds. The same
check then follows in the body, where it logs with `violation::report` and fails safely in
release builds. A contract written as `ensures` on a function whose body has already turned
the violation into `None` would never fire, so none is written that way (review M-4).

| Function | Helper and contract | In the body (release builds) |
|----------|---------------------|------------------------------|
| `AgentHost::try_from` | None: the working directory is input | Returns `PlacementError::Local` |
| `AgentEnvs::resolve` | `check_agent_env(&handle)`: `requires(!env.id().is_local(), "an agent's environment is never the local one")` | The same check; `violation::report` and `None` |
| `run_agent` (private `async fn`, no attribute on it) | `check_agent_env(&env)` | The same check; `violation::report` and `SpawnFailed` |
| `EnvHandle::agent_host_facts` | `check_facts_kind(id, &facts)`: `requires(facts' kind agrees with id, "an environment reports facts of its own kind")` | The same check; `violation::report` and an `EnvOp::HostCheck` error |
| `core::event::check_shell_job` | `check_agent_job(job)`: `requires(match job.origin { AgentSignIn(host) => job.env == *host.as_env_id() && !job.env.is_local(), User => true }, "an agent's sign-in runs only where the agent runs")` | The same check; `violation::report` and `Err` |
| `placement::assess` | `ensures(matches!(facts, HostFacts::Local) -> matches!(ret, Assessment::Refused(_)), "the local environment is always refused")`; `ensures(matches!(ret, Assessment::Allowed) -> no refusing finding in facts, "a refusing finding is never allowed")` | Not needed: the function is total and pure, and nothing turns a result into a default before the contract sees it |

Tests:

- Each `requires` helper has a unit test with `#[should_panic(expected = "…")]` and the
  `cfg_attr(not(debug_assertions), ignore = …)` of AGENTS §7.5. `AgentEnvs::resolve` is tested
  that way in `env/agent.rs`, with a resolver that returns `MemoryEnv::new()`.
- [`tests/release_contracts.rs`](../tests/release_contracts.rs) calls the public items: it
  checks that `AgentEnvs::resolve` with such a resolver returns `None` and logs, that
  `AcpService::start` with it starts no process and reports the failure, and that
  `check_shell_job` refuses a local sign-in job and logs. These cases need the `test-util`
  feature for `MemoryEnv`, so the test target declares it in `required-features`.

### 5.13 Errors

`PlacementError` and `ProbeError` are `thiserror` enums. Each becomes a variant of
`guru::Error` with `#[from]`, as `DevcontainerParseError` did in devcontainer plan P1, so that
[`tests/error_types.rs`](../tests/error_types.rs) accepts them. Variants carry structured data,
not formatted text (AGENTS §6.1, review M-4):

| Variant | Data |
|---------|------|
| `Local` | None: neither `EnvId::Local` nor `HostFacts::Local` has more to say. The core adds the working directory to its own message |
| `NotDevcontainer` | `name: ContainerName` |
| `SameMachine` | `host: SshHost`, `dir: PathBuf` (the control directory) |
| `SharedDirectory` | `host: SshHost`, `dir: GuruDir`, `path: PathBuf` |
| `GivesControl` | `name: ContainerName`, `findings: Vec<Finding>` (the refusing ones) |
| `Refused` | `host: AgentHost`, `findings: Vec<Finding>` (those the user refused) |
| `Unchecked` | `host: AgentHost`, `cause: CheckFailure` |

`CheckFailure` names what failed: the probe's output (`ProbeError`), the probe's timeout, a
local probe file (with its `io::ErrorKind`), the engine's output (missing `HostConfig`,
unreadable `Mounts`, an invalid `Id`), or the environment (`EnvErrorKind` and its message).
`ProbeError` covers output that is too long, has the wrong number of lines, or is not UTF-8,
and never holds the output or a token.

`Display` gives one line for every variant. `GivesControl` and `Refused` say "(see the agent
transcript)", and the transcript lists their findings, one per line. Messages are lowercase,
have no trailing punctuation, and name the host or directory. Outside text, such as container
names, paths, capability names, and `SecurityOpt` entries, goes through `make_visible` before
it is joined into a message, so that a line break in it cannot add a line (review L-2).

---

## 6. Security

### 6.1 Threats and mitigations

| Threat | Mitigation | Evidence (planned tests) |
|--------|------------|--------------------------|
| An agent starts in a local project | E1, E2, E3, E5, and `HostFacts::Local` | `core/editor/agent_tests.rs::agent_new_in_a_local_directory_is_refused_and_starts_nothing`; `env/agent.rs::a_resolver_that_gives_the_local_environment_panics_in_debug_builds`; `placement.rs::the_local_environment_is_always_refused`; `tests/pty.rs::an_agent_is_never_started_in_a_local_folder` |
| A bug passes the local environment below the core | E3, E5, and E7 check in the body as well; E8 keeps the service from naming it | `tests/release_contracts.rs::a_local_environment_given_to_the_acp_service_is_refused_and_logged`; `tests/layering.rs` |
| An agent's sign-in runs locally through the terminal handover | E7 in `carry_out`, before the terminal is released, and in `run_with_terminal` | `app/event_loop.rs::a_local_agent_sign_in_is_refused_without_releasing_the_terminal`; `app/jobs.rs::run_with_terminal_refuses_a_local_agent_sign_in`; `core/event.rs::check_shell_job_refuses_a_local_agent_sign_in` |
| An agent's command runs locally | E6 | `acp/tests.rs::terminals_run_only_in_the_agents_environment` |
| A configuration or build turns the rule off | There is no key or option, and no test hook: tests use a fake engine instead of a bypass (D2) | `config` test: `agent_keys_cannot_choose_where_an_agent_runs` |
| `ssh://localhost` as the same user | Control directory probe | `tests/remote.rs::an_agent_on_the_test_sshd_is_refused_as_this_machine` (the test's `sshd` is this machine, as the same user); `env/ssh.rs` tests with a fake `ssh` |
| A home directory shared over NFS | Home, state, and configuration directory probes | `env/ssh.rs::a_host_that_reads_the_home_token_shares_the_home_directory`, `::a_host_that_reads_the_state_token_shares_the_state_directory`; `placement.rs::a_shared_home_directory_is_refused` |
| A probe that hangs | 15-second timeout, remote process killed, failure not cached | `env/ssh.rs::a_probe_that_does_not_answer_times_out_and_is_tried_again` |
| A forwarded SSH agent, ports, X11, or a tunnel | E9 options | `env/ssh.rs::every_ssh_command_clears_forwarding`; `tests/remote.rs::commands_on_the_host_see_no_forwarded_agent` (its `ssh_config` sets `ForwardAgent yes`) |
| A master started without the options, still running | E9 salted control socket names | `env/ssh.rs::control_sockets_are_named_with_the_hardening_tag`; `tests/remote.rs::a_master_under_the_old_name_is_not_used` |
| A container replaced under the same name after the check | E10: `exec` by id; acknowledgements by id | `env/container.rs::commands_name_the_inspected_id`, `::a_container_made_again_disconnects_and_is_inspected_again`; `placement.rs::an_acknowledgement_for_another_container_id_is_ignored`; `agent_tests.rs::an_answer_is_remembered_for_the_container_and_not_for_its_successor` |
| A container that hands over this machine, through a directory, one file, or a socket | Every declared mount, resolved, with the rules of §5.7 | `env/container.rs::declared_mounts_keep_single_file_and_socket_mounts`, `::declared_mounts_survive_unverifiable_containers`, `::missing_or_malformed_mounts_fail_the_check`, `::bind_volumes_count_as_bind_mounts`; `placement.rs` table tests, among them `::a_file_inside_a_guru_directory_is_refused`, `::the_session_bus_and_user_systemd_are_refused`, `::engine_sockets_are_refused_without_xdg_runtime_dir`, `::paths_through_links_and_missing_paths_are_compared_resolved` |
| A label that claims a wide project folder | The project folder rules | `placement.rs::a_project_folder_of_home_counts_as_none`, `::a_project_folder_that_is_not_mounted_counts_as_none`, `::credentials_inside_the_project_are_asked_about` |
| A container that weakens isolation | Asking findings, refusing first, remembered by container id | `agent_tests.rs::a_privileged_devcontainer_is_asked_about_with_refuse_first`, `::a_new_finding_asks_again`, `::stopping_a_session_removes_its_host_question`, `::start_anyway_after_the_question_starts_the_agent`, `::refusing_the_host_question_fails_the_session` |
| Engine output in another dialect | §5.7 dialect rules | `env/container.rs::null_arrays_are_empty_and_wrong_types_fail_the_check`, `::security_options_with_either_separator_are_found`, `::namespace_paths_count_as_host_namespaces` |
| A hostile container name, path, or capability in a question or message | `make_visible` on every outside part before joining; one-line messages | `agent_tests.rs::host_questions_show_outside_text_visibly`, `::a_refused_start_shows_one_line_in_the_message_area` |
| Crafted `inspect` or probe output | Bounded reads, `Result` parsing, fuzz targets | `tests/fuzz.rs::fuzz_container_inspect`, `::fuzz_probe_output` |
| Probe files left behind, read by others, or removed while in use | `O_EXCL`, `O_NOFOLLOW`, 0600, owner checked; removed after use, and at startup only when an hour old | `env/probe.rs::probe_files_are_new_private_and_removed`, `::a_linked_directory_is_refused`, `::cleanup_leaves_young_files_alone` |

### 6.2 What remains

These are accepted risks, to be listed in the security review once the plan is built:

- **The user's answers.** A user who answers "Start anyway" for a privileged container gives
  the agent about their own access to the host (AGENTS §4.1). guru asks, with refusing first,
  but cannot judge the answer.
- **The programs the user chose.** guru trusts the container engine named by
  `[container] engine` and the `ssh` program on this machine: it relies on the engine to
  isolate containers and to report `inspect` truthfully, and on `ssh` to honor its options.
  They are programs the user configured, like `shell`, `[make]`, and
  `[language_servers]`. Project files cannot set `[container]` or `[remote]` (G21). This is
  also why the end-to-end tests may point `[container] engine` at a fake engine without
  weakening R4: the user's own configuration already decides which programs guru runs
  (review L-3).
- **The host the user chose.** An agent on an SSH host can reach whatever that host can reach:
  other machines on its network, and this machine through any service it exposes there. guru
  protects this machine's files, credentials, and guru's own connections, not the network.
- **Probes see paths, not file systems.** A directory of this machine that the host sees under
  another path is not found ([§5.6](#56-ssh-hosts)).
- **Labels can be set by anyone with the engine.** They are the user's own engine and
  containers. The findings are what protect, and a label cannot widen the project folder past
  the rules of §5.7.
- **The scanner is a tripwire.** E8 cannot see every way to write the local environment. The
  runtime checks are the enforcement.
- **Container escapes.** Kernel or runtime vulnerabilities that break out of a container are
  out of scope, as they are for devcontainers in general.
- **What is inside the devcontainer.** Credentials that the user installs in the devcontainer
  or on the host, such as provider keys and Git tokens, are the agent's to use. That is how
  agents sign in today (design Q2).

---

## 7. Responsiveness and Performance

- **Few new processes for containers.** The container's facts come from the `inspect` that
  already runs on connect, a resolved path and a `stat` per mount on this machine, and one
  `volume inspect` per named volume, only when an agent starts.
- **One round trip for SSH.** The probe runs once per connection, only when an agent starts,
  and for at most 15 seconds. Users who never start an agent pay nothing.
- **No session waits for another.** Facts are gathered in each session's own task, never on
  the ACP manager's loop, and sessions on the same connection share one check. The header
  shows `starting` meanwhile, as it does today while the process starts.
- **Nothing waits on the UI thread.** The questions use the existing agent question queue.
- **Hot paths are untouched.** The assessment is a pure function over a few dozen values,
  called once per start.

---

## 8. Phases

Each phase can be reviewed as one pull request, and each passes every check in AGENTS §15.
P1 alone satisfies R1 and R2 for the environment kinds. P2 to P4 close the routes in disguise,
P5 makes the rule easy to live with, and P6 protects data.

### P0 Decisions

The maintainer settles [§11](#11-decisions) and the open questions that block phases (Q1 for
P1; Q2 for P2; Q3, Q4, and Q5 for P3 and P4), and approves the public items of
[§5.11](#511-types-and-messages).

### P1 Enforcement (M)

- `core::agent::placement` with `AgentHost` and `PlacementError::Local`.
- `StartRequest.env`, `Session.env`, and `Agent.env` become `AgentHost`. `agent_new` checks the
  agent's name and the working directory, then refuses a local directory before it creates
  anything, with the message for a remote current buffer (E1).
- `env::AgentEnvs` and `check_agent_env` (E3), and the checks in `run_agent` (E5),
  `run_terminal`, `read_file`, and `forward_placed` (E6). `AcpService::start` takes
  `AgentEnvs`, and `app/mod.rs` builds it from the registry.
- `ShellOrigin` on `ShellJob` and `check_shell_job`, called in `carry_out` before the terminal
  is handed over, in `run_with_terminal`, and in the dispatcher (E7).
- The identifier check of `tests/layering.rs` for `src/acp/`, with scanner tests for
  `use crate::env::*;`, `EnvId::default()`, and a bare `LocalEnv` (E8).
- Tests move: `agent_tests.rs` and `acp/tests.rs` use `container://test` or `ssh://test` ids,
  with `MemoryEnv::with_id` and `AgentEnvs` built by a helper in `src/testing/`. The inline
  test in `acp/service.rs` uses an `AgentHost`. The tests of a hostile resolver go to
  `env/agent.rs` and `tests/release_contracts.rs`.
- The agent tests in `tests/pty.rs` run guru with `[container] engine` set to a fake engine
  script (like `fake_engine_inspecting` in `env/container.rs`) whose `exec` runs the fake agent
  on this machine. They open `container://fake/{home}/f.txt` and run
  `:tcd container://fake/{home}` before `:Agent new fake`, because opening a remote file does
  not change the working directory (review M-3).
- `tests/remote_matrix.rs` gains an agent scenario: refused on the local row, run on the SSH
  and container rows.
- Release-contract cases ([§5.12](#512-contracts)). The help, README, and AGENTS updates for
  the rule ([§10](#10-documentation)).
- **Exit:** no path from any command starts an agent, an agent's command, or an agent's sign-in
  in `EnvId::Local`; every test that used to run an agent locally runs it in a fake container.

### P2 Devcontainers only, and the host check (M)

- `parse_inspect` reads `Id` (checked) and the CLI's labels. Every `exec` names the id, and an
  engine's "no such container" becomes a lost connection (E10).
- `Environment::agent_host_facts` with the fail-closed default, `EnvOp::HostCheck`, the
  facade's kind check, the conformance case, and the implementations for `LocalEnv`,
  `ContainerEnv` (`id`, `name`, `devcontainer`, `project`), and `MemoryEnv::set_host_facts`.
- The session's start task: `Phase::Checking`, facts and assessment inside the task, cancelled
  by the kill token; facts kept per connection only on success.
- `assess` refuses `NotDevcontainer` (pending D3).
- The fake engine of the pty tests prints an `Id`, the CLI's labels, and an empty `HostConfig`
  object from `inspect`, so that its container counts as a devcontainer with no findings.
- The `fuzz_container_inspect` target.
- **Exit:** an agent starts in a container only if the container carries the CLI's labels, and
  every command after the check goes to the container that was checked.

### P3 SSH hosts (M)

- E9 in `common_args` and `control_paths`.
- `env/probe.rs` (probe files and their cleanup), `random_token` moved to `env`,
  `SshEnv::agent_host_facts` with the four probes, the timeout, and the shared once-cell,
  `parse_probe_output`, `LocalDirs` from `app::paths`, and the cleanup at startup.
- The `fuzz_probe_output` target. The real-program tests in `tests/remote.rs`: the loopback
  refusal on the test's own `sshd`, no forwarded agent with `ForwardAgent yes` in the test's
  `ssh_config`, and no use of a master under the old name.
- The help for `:Remote` and agents on hosts: forwarding is off, and a dedicated account is
  the way to run an agent on this machine's hardware.
- **Exit:** an agent is refused on a host that is this machine as the same user, or that shares
  the home directory or guru's state or configuration; no guru connection forwards anything.

### P4 Container findings (L)

- `Inspected.declared`, with `volume inspect` for named volumes and the fail-closed parsing of
  `Mounts`.
- `resolve_near`, `LocalDirs` with the host-control sockets, the project folder rules, and the
  `HostConfig` dialects.
- `Finding`, `Tier`, `rank`, and `assess` for containers.
- `Acknowledged`, `AgentEvent::HostQuestion`, `Question::Host`, its handling in
  `drop_agent_questions` and `agent_answered`, the capped and sorted question, and the
  one-line messages of `StartFailed`.
- The real-program tests in `tests/remote.rs` with Podman: a privileged container is asked
  about; a container that mounts the home directory, the engine's socket, or one file of
  guru's configuration is refused; a container recreated under the same name asks again; and
  a plain devcontainer starts.
- **Exit:** every finding of [§5.7](#57-container-findings) is refused or asked about as
  listed, with tests for each.

### P5 From a local project to its devcontainer (M, after devcontainer plan P3)

- `Pending::Agent`, the question of [§4.2](#42-in-a-local-folder) under the devcontainer plan's
  gate, the cleanup of `Pending::Agent` on every way the flow can end, and the direct call of
  `agent_new` in the new tab page ([§5.9](#59-from-a-local-project-to-its-devcontainer-p5)).
- A pty test with the fake engine and a fake `devcontainer` script, and core tests for a
  mistyped name, keys typed during discovery, a busy file service, and refused trust.
- **Exit:** `:Agent new` in a local project with a devcontainer configuration ends with the
  agent running in the container, after the trust question.

### P6 Buffers on both sides of a bind mount (M)

- `EnvInfo.mounts` and `mount_points`, the mapping helper, and the mapped clean start, writes,
  reject, reads, and attachments ([§5.10](#510-buffers-on-both-sides-of-a-bind-mount-p6)).
- **Exit:** no agent write or reject through a mount overrides unsaved changes in a local
  buffer of the same file without asking, and a choice of the agent's version leaves no stale
  W12 question behind.

---

## 9. Test Plan

| Level | Tests |
|-------|-------|
| Pure (`core/agent/placement.rs`) | `AgentHost` refuses `Local` and accepts SSH and container ids; `assess` over a table of facts covering every finding, both tiers, the project folder rules, acknowledgements (for this container id, for another id, partial, stale, refusing ones ignored), the local environment, and checks that could not run; `rank` order; `parse_probe_output` on good, short, long, extra-line, and non-UTF-8 output |
| Core (`core/editor/agent_tests.rs`, `core/event.rs`) | Local refusal creates nothing and sends no effect; the message for a remote current buffer; a mistyped name is reported first; the question's order, default, cap, and keys; acknowledgements remembered by container id; stop and restart remove the host question; a late answer is ignored; refusing fails the session; outside text shown visibly; one-line messages; `check_shell_job` |
| Service (`acp/tests.rs`) | Refused facts start no process (the `MemoryEnv` records spawns); asked facts send `HostQuestion`, set the agent down, and spawn only after a `Start` with a matching acknowledgement; a stop during the check ends it; one session's slow check does not hold up another; terminals and reads use the session's host |
| Environments | `env/agent.rs`: `AgentEnvs` with a hostile resolver panics in debug builds. `env/container.rs`: declared mounts, bind volumes, `Id` and `exec` by id, recreation, isolation settings and dialects, labels, failures that fail closed. `env/ssh.rs`: forwarding options on every command, the salted name, the probe command's positional parameters, matching, non-matching, timeout, failure not cached, coalesced checks, with a fake `ssh`. `env/probe.rs`: exclusive private files, owner check, links refused, cleanup by age. `env/hostpath.rs`: `resolve_near` through links and missing components. Conformance: facts agree with the id |
| App | `app/event_loop.rs`, `app/jobs.rs`, `app/dispatch.rs`: a local agent sign-in job is refused at each boundary, before the terminal is released; `app/paths.rs`: `LocalDirs` from an injected `EnvLookup`, including the `/run/user/{euid}` forms without `XDG_RUNTIME_DIR` |
| Configuration | No `[agents]` key chooses where an agent runs; unknown keys are reported |
| Layering | `tests/layering.rs`: the identifier check for `src/acp/` and its scanner tests |
| Release contracts | Each new `requires`: refused and logged, never spawned ([§5.12](#512-contracts)) |
| Fuzz | `fuzz_container_inspect`, `fuzz_probe_output` |
| End to end (`tests/pty.rs`) | The existing agent tests through a fake container engine, after `:tcd`; `:Agent new` in a local folder shows the message and the fake agent never starts (it would write a marker file); P5's offer, start, and agent |
| Matrix (`tests/remote_matrix.rs`) | A new agent scenario: refused on the local row, run on the SSH and container rows |
| Real programs (ignored by default; `remote` CI job) | Loopback refusal on the test `sshd`; no forwarded agent over guru's master; no master under the old name used; Podman: privileged asked, home mount, engine socket, and a single file of guru's configuration refused, a recreated container asked again, a plain devcontainer started; Docker shapes where CI has Docker |

The fake container engine and `MemoryEnv` facts stand in for real containers, so the default
suite stays hermetic (AGENTS §13). No test needs a bypass of the rule ([D2](#11-decisions)).

---

## 10. Documentation

| Document | Change |
|----------|--------|
| [`runtime/doc/agent.md`](../runtime/doc/agent.md) | `:Agent new` (where agents run, and `:tcd` for a remote file opened from a local directory); the presets' install text; a new section `{#agent-hosts}` with the rule, the checks, the question, and the move from a local project to its devcontainer |
| [`runtime/doc/remote.md`](../runtime/doc/remote.md) | SSH connections forward nothing, and masters from older versions are not used; agents on hosts and the probes; a dedicated account; container commands name the container's id |
| [`README.md`](../README.md) | The agent paragraph: agents run in the project's devcontainer or on an SSH host |
| [`AGENTS.md`](../AGENTS.md) | §2.4 (agents run in a devcontainer or on an SSH host), §8.2 (the identifier rule for `src/acp/`), §13 (pty agent tests through a fake engine and `:tcd`; `MemoryEnv::set_host_facts`; the release-contract target needs `test-util`) |
| Design | D24 revised, and a new decision D42 recording the rule; §16.2, §16.6, §10.3 (forwarding), §10.4 (`exec` by id), and §21. Where to record it is Q7 |
| Security review | The agent rows of §1, and §7's accepted risks ([§6.2](#62-what-remains)) |
| Module docs | `core/agent/mod.rs`, `core/agent/config.rs`, `core/editor/agent.rs`, and `acp/mod.rs` describe agents as running in the project's environment; they say where agents may run |

---

## 11. Decisions

All are proposed and wait for the maintainer. The review of 2026-12-31 endorsed D1 to D10 and
the recommendations for Q1 to Q6 (its §6).

| # | Decision | Proposal | Why |
|---|----------|----------|-----|
| D1 | The local environment when guru itself runs in a container | Still refused: `EnvId::Local` never holds an agent | Telling "inside a container" apart is a guess. More importantly, an agent there shares guru's own configuration, trust records, and SSH control sockets, and can change how guru behaves. In this repository's devcontainer, agents can still run in a nested Podman devcontainer or on a host (Q1) |
| D2 | A bypass for tests | None, not even with `test-util`: tests run agents through a fake container engine | `--all-features` builds `test-util` into the binary, and a hook there is a bypass anyone can build |
| D3 | Which containers count | Only devcontainers, recognized by the CLI's labels | The request names devcontainers. The findings protect either way, so broadening later is safe (Q2) |
| D4 | Forwarding | Cleared on every `ssh` guru runs, not only for agents | guru never needs forwarding. One master per host stays. `:!` loses a forwarded agent, and the help says so (Q6) |
| D5 | SSH probes | Token probes of the control, home, state, and configuration directories; refuse a match; fail closed when the check cannot run | Tests the dangerous capability directly (reading guru's private files) and works on any POSIX host |
| D6 | Container findings | Two tiers as in §5.7; answers remembered by container id for the session of guru | Refuse what hands over control; ask about what weakens isolation, which this repository's own devcontainer does (privileged) |
| D7 | Host facts on the `Environment` trait | A new method whose default fails closed | A new environment type can never hold an agent until it says what it is |
| D8 | A local project with a devcontainer | Offer to start it and run the agent there (P5), never start it silently | Starting a devcontainer runs project code locally (`initializeCommand`) and needs trust |
| D9 | Buffers across a bind mount | Map verified mounts for the clean start, writes, reject, reads, and attachments (P6) | The P5 flow makes two buffers of one file likely; no user data may be lost |
| D10 | Design D24 | Keep it (agents run in the project's environment, the tab page's working directory) and add D42: that environment must be a devcontainer or an SSH host, and the checks of this plan apply | The reason for D24, the agent seeing the project's file system, still holds |
| D11 | How guru names a container after inspecting it | By its `Id`, for every `exec`, not only for agents *(added after review H-4)* | What was checked is what runs (R16). A container made again under the name disconnects and is inspected again, which is what a user would expect anyway |
| D12 | SSH control socket names | Hash a hardening tag with the id, and change the tag whenever the master's options change *(added after review H-4)* | A master's forwarding cannot be removed after it starts. The cost is one new connection per host after an upgrade |

**Approvals needed:** the public items of [§5.11](#511-types-and-messages), including the
change to the `Environment` trait; D4, which changes the behavior of every SSH connection; D11,
which changes how every container command names its container; and D1, which leaves users who
run guru inside a container without agents in that container. No new dependency, no `unsafe`,
and no deviation from Vim.

---

## 12. Open Questions and Later Work

| # | Question | Recommendation |
|---|----------|----------------|
| Q1 | Should guru allow local agents when it runs inside a container (the alternative to D1)? | No (D1) |
| Q2 | Should any container that passes the findings count, not only devcontainers (D3)? | Not now. Revisit after P4, since the findings would protect plain containers equally |
| Q3 | Should privileged containers be refused outright instead of asked about? That would rule out agents in this repository's own devcontainer, except in a nested one | Ask (D6), because that devcontainer is privileged on purpose (nested Podman) |
| Q4 | Should a shared home, state, or configuration directory (NFS homes on clusters) be asked about instead of refused? | Refuse: the agent could change the user's files, guru's settings, and trust, and run code locally at the next login or start |
| Q5 | Should a host-control socket be asked about instead of refused, for "Docker outside of Docker" devcontainers? | Refuse: the socket starts containers that mount `/`, and the session bus starts processes here |
| Q6 | Clear forwarding on every connection (D4), or run a second, hardened master only for agents? | Every connection: simpler, and guru needs no forwarding |
| Q7 | Where should the design be recorded: update the documents in `designs/completed/` or add a design note? (The devcontainer plan asks the same, its Q4.) | The review recommends keeping `designs/completed/` frozen and writing a design document per feature as `designs/<topic>_<YYYY-MM-DD>.md`, moved to `designs/completed/` once built. One answer for both plans |
| Q8 | *(Settled on 2026-12-31: the plan follows the convention of AGENTS §3, `<topic>_<YYYY-MM-DD>.md`, and is named `agent-protection_2026-12-31.md`.)* | — |
| Q9 | Should opening a remote file in a new tab page (`guru ssh://…/f.txt`, `:tabe container://…`) set that tab page's working directory to the file's directory? It would let `:Agent new` work there without `:tcd` (review M-3) | Not in this plan: it changes Vim's working-directory behavior for every remote file. The message of [§4.2](#42-in-a-local-folder) says what to do |

**Later work:** a container per agent session that guru starts itself from the project's
devcontainer image, with only the project mounted; network egress rules for agent containers;
devcontainers of projects on SSH hosts (with the devcontainer plan).

---

## 13. Requirements Traceability

| Requirement | Phases | Main tests |
|-------------|--------|------------|
| R1 Devcontainer or SSH | P1, P2 | `agent_new_in_a_local_directory_is_refused_and_starts_nothing`; the pty agent tests through the fake engine; the matrix's SSH and container rows |
| R2 Never local | P1 | E1–E8 tests; `the_local_environment_is_always_refused`; release-contract cases |
| R3 Commands and sign-in | P1 | `terminals_run_only_in_the_agents_environment`; `a_local_agent_sign_in_is_refused_without_releasing_the_terminal`, `run_with_terminal_refuses_a_local_agent_sign_in` |
| R4 Nothing turns it off | P1 | `agent_keys_cannot_choose_where_an_agent_runs`; no `test-util` override (D2) |
| R5 Layers | P1 | `a_resolver_that_gives_the_local_environment_panics_in_debug_builds`; `tests/layering.rs`; release-contract cases |
| R6 Same machine, shared directories | P3 | `an_agent_on_the_test_sshd_is_refused_as_this_machine`, `a_host_that_reads_the_home_token_shares_the_home_directory`, `a_host_that_reads_the_state_token_shares_the_state_directory` |
| R7 Devcontainers and isolation | P2, P4 | `placement.rs` finding table; `declared_mounts_keep_single_file_and_socket_mounts`; `a_privileged_devcontainer_is_asked_about_with_refuse_first`; Podman tests |
| R8 No forwarding | P3 | `every_ssh_command_clears_forwarding`, `commands_on_the_host_see_no_forwarded_agent` |
| R9 Guidance in local projects | P1, P5 | The local and remote-buffer message tests; P5's pty test |
| R10 UI never blocks; timeouts | P2–P4 | `one_sessions_slow_check_does_not_hold_up_another`; `a_probe_that_does_not_answer_times_out_and_is_tried_again` |
| R11 `Result` for input, helper contracts, checks in bodies | P1–P4 | The `should_panic` helper tests; release-contract cases; parsers return `Result` |
| R12 Safe questions | P4, P5 | Question order, default, and cap tests; questions wait for Normal mode; keys typed during discovery turn P5's question into a message |
| R13 No data lost | P6 | The mapped clean start, write, keep-the-agent's-version, and reject tests |
| R14 Fuzz targets | P2, P3 | `fuzz_container_inspect`, `fuzz_probe_output` |
| R15 Documentation | P1, P3, P5 | Review of [§10](#10-documentation) |
| R16 What was checked is what runs | P2, P3, P4 | `commands_name_the_inspected_id`, `a_container_made_again_disconnects_and_is_inspected_again`, `a_master_under_the_old_name_is_not_used`, `an_acknowledgement_for_another_container_id_is_ignored` |

---

## 14. Risks

| Risk | Mitigation |
|------|------------|
| Users of local agents lose them on upgrade | The message names the way forward, P5 offers the devcontainer, and the release notes and help explain why. The 0.2.0 version marks the change |
| Podman and Docker report `inspect` differently, or change it | The dialect rules of §5.7; anything unexpected fails closed. The real-program tests run both shapes, and the fuzz target covers malformed output |
| Comparing mount sources with local paths refuses a safe container on a remote engine | The message says what matched. Q2 and later work (a container per session) offer ways out |
| Clearing forwarding breaks a user's `git push` from `:!` on a host | The help explains how to give the host its own keys. Q6 records the alternative |
| Naming containers by id surprises a workflow that recreates a container while guru is attached | guru disconnects and inspects the new container on the next use, which reports the change in the status line |
| A probe file appears briefly in the home directory | Its name starts with `.`, it is 0600, and it is removed within seconds, or at the next start if guru crashed |
| The scanner of E8 misses a new way to write the local environment | The runtime checks E3, E5, and E7 enforce the rule in every build |
| The question becomes routine and users always answer "Start anyway" | Asked once per container per session, with the riskiest findings first. Refusing findings cannot be answered away |
| P5 depends on the devcontainer plan | P1 to P4 stand alone; until P5, the message tells users to run `:Container up` |

---

## 15. Review of 2026-12-31

A review of the first draft against the code found six high, six medium, and three low
problems ([the review](../designs/agent-protection_2026-12-31.md)). Each was checked against the
code before the plan was changed, and each held.

| # | Finding | Severity | Checked against the code | Addressed in |
|---|---------|----------|--------------------------|--------------|
| H-1 | E7 guarded the dispatcher, but an agent's terminal sign-in is a terminal job, which `carry_out` hands to the screen without the dispatcher | High | `event_loop.rs::carry_out` matches `ShellMode::Terminal` before `dispatch`; `dispatch` refuses terminal jobs | E7 in §5.3 (`check_shell_job` at every boundary, before the terminal is released); `ShellOrigin::AgentSignIn(AgentHost)` in §5.2 and §5.11; §5.12; §6.1; P1 |
| H-2 | `verify_mounts` drops single-file and socket mounts, and every mount when it cannot verify them, so facts built from it would miss engine sockets and all mounts of rootful engines | High | `container_sees` opens both sides as directories; `verify_mounts` clears the list when `own_mount_namespace` fails | §5.7 ("Every declared mount": a separate `declared` list, fail closed on unreadable `Mounts`); P4. While addressing it, the plan also counts `local`-driver volumes that bind a host directory, which hide the directory behind a volume path |
| H-3 | One-way containment for guru's directories; paths that do not exist or go through links; a label that claims a wide project folder; the session bus and user systemd | High | `remote_setup` puts the askpass socket and `ssh/` in one private directory; `paths::resolve` does not canonicalize | §5.7 (bidirectional `MountsGuruDir`, `resolve_near`, the project folder rules, the host-control socket list with the `/run/user/{euid}` forms, `Credentials` and `Socket` even inside the project, `Unresolved`); §5.4 (`LocalDirs`); P4 |
| H-4 | `open` attaches to any master at the control path, which may have been started without E9's options; `exec` names the container by its name | High | `SshEnv::open` reuses a master when `session.check()` succeeds; `exec_prefix` pushes `self.name` | E9 (salted names, `ForwardX11Trusted=no`, `Tunnel=no`) and E10 in §5.3; §5.6; §5.7; R16; D11, D12; P2, P3 |
| H-5 | After a host question the agent stayed `Spawning`, so the next `Start` was refused; gathering facts on the manager's loop would block every session; `:Agent stop` left the question alive, and refusing it had no process to report the failure | High | `Manager::start` refuses unless `Phase::Down`; `drop_agent_questions` drops only questions with a request, and sign-ins | §5.8 (`Phase::Checking`, facts in the session's task, `Phase::Down` before `HostQuestion`, cleanup on stop, refusal handled by the core); §5.4; P2, P4 |
| H-6 | Acknowledgements carried no container id, so a container made again under the same name inherited them | High | §5.11 of the draft: `acknowledged: Vec<Finding>`, `assess` without an id | `Acknowledged { container_id, findings }` in §5.8 and §5.11; `assess` ignores another id; P4 |
| M-1 | The probes missed a shared home without `~/.config/guru`; no timeout; line framing; no exclusive-file helper; errors cached | Medium | `spawn_process` has no timeout; `open_private_file` appends; `write_private` renames a temporary file | §5.6 (home probe, distinct tokens without line breaks, 15-second timeout, `env/probe.rs`, cleanup by age, only success cached); §5.4; P3 |
| M-2 | P6 left the local buffer modified after "keep the agent's version", let a reject write under local edits, mapped files under a more specific mount, and sent host paths | Medium | `agent_restore_file` checks only the container buffer; `host_path` checks `mount_points` | §5.10 (mount points, the keep and reject cases, reads and attachments); P6 |
| M-3 | Opening a remote file from the command line leaves the working directory local, so `:Agent new` and P1's pty tests would be refused | Medium | `EditorConfig::cwd` is the startup directory; `agent_new` uses `current_dir()` | §4.1, §4.2, §4.7 (the message for a remote current buffer); P1 (`:tcd` in the pty tests); Q9 |
| M-4 | `PlacementError::Local` carried data its constructors lacked; the facade's contract and conformance were missing; an `ensures` after a body fallback never fires; `run_agent` is a private `async fn`; `AgentEvent`'s hand-written impls | Medium | `EnvHandle::spawn` shows the helper-first pattern; `EnvOp` has no host check | §5.12 (helper-first pattern, tests), §5.13 (structured variants, `Local` without data), §5.4 (facade check, `EnvOp::HostCheck`, conformance), §5.11 (`AgentEvent`) |
| M-5 | The layering scanner keeps only paths of two or more segments, ignores glob imports, matches prefixes, and cannot see `EnvId::default()` | Medium | `collect_paths` keeps `path.len() > 1`; `violations` matches prefixes | E8 in §5.3 (identifier check, `AgentEnvs` moved to `env`, E8 called a tripwire); §6.2; P1 |
| M-6 | P5 must check the agent's name first, gate its question, clear its pending state on every failure, and call `agent_new` directly | Medium | The devcontainer plan's §5.6.1 and its review findings 3 and 4 | §4.2, §5.9, P5 |
| L-1 | `inspect` dialects: `null` arrays, `:` in security options, Podman's `systempaths` and `unmask`, `ns:` modes | Low | — | §5.7 ("`HostConfig` dialects"); `CgroupnsMode` considered and left out, with the reason |
| L-2 | Long lists push the container's name off the question; multi-line text in the one-line error area | Low | `draw_prompt` keeps the last rows; `StartFailed` passes its text to `error` | §4.5 (sorted, capped question; full list in the transcript), §4.7 (one-line messages), §5.13 (`Display`, `make_visible` before joining) |
| L-3 | The trust in the configured engine and `ssh` was not stated, so the fake-engine tests looked like a bypass of R4 | Low | `config/project.rs` refuses `[container]` and `[remote]` in project files | §6.2 ("The programs the user chose") |

---

## 16. Revision History

| Date | Change |
|------|--------|
| 2026-12-31 | First draft. |
| 2026-12-31 | Renamed from `agent-protection.md` to follow the naming convention (Q8 settled). |
| 2026-12-31 | Addressed the design review of the same day (§15). E7 now covers every shell-job boundary, before the terminal is released; the host check keeps every declared mount, resolves paths through links and missing components, checks guru's directories in both directions, validates the project folder, and refuses the session bus and user systemd; container commands name the inspected id and SSH control sockets carry a hardening tag (R16, D11, D12, E10); the host question has a full lifecycle, and acknowledgements are tied to the container's id; the probes cover the home directory, with distinct tokens, a timeout, an exclusive-file helper in `env`, and cleanup by age; P6 covers the keep and reject cases, mount points, reads, and attachments; the refusal explains a local working directory with a remote buffer; contracts follow the helper-first pattern; the layering check covers identifiers, with `AgentEnvs` moved to `env`; P5 checks the name first, gates its question, and calls `agent_new` directly; `inspect` dialects, one-line messages, and the trust in the configured programs are stated. Added R16, D11, D12, Q9, and §15. |
| 2026-12-31 | Corrected after the code review of the built phases (`code_reviews/agent-protection.md`): paths resolve through dangling links, host-control directories and the SSH agent's socket are compared both ways, Podman's bind volumes and device volumes count and network-share volumes fail the check (§5.7), and local buffers follow every agent save across a mount (§5.10). The settled design is recorded in `designs/agent-protection_2026-12-31.md`. |
