# guru: Agent Protection Plan

| | |
|---|---|
| **Status** | Draft: waiting for the maintainer's decisions ([§11](#11-decisions)) and approval of the public items ([§5.11](#511-types-and-messages)) |
| **Date** | 2026-12-31 |
| **Feature** | AI agents run only in a devcontainer or on an SSH host, never in the local environment |
| **Revises** | Design D24, §16.2, §16.6, and §21 of the [initial design](../designs/completed/initial_design_2026-12-13.md); the agent rows of the [security review](../designs/completed/security_review_2026-12-25.md) |
| **Builds on** | Design §10.3 (SSH) and §10.4 (devcontainers); the [devcontainer detection plan](feature-devcontainer-detection_2026-12-26.md), whose phases P2 and P3 phase P5 here needs |
| **Related documents** | [AGENTS.md](../AGENTS.md), [rust-instructions.md](../rust-instructions.md) |

Today an agent runs in the environment of the project it works on (design D24): on this machine
for a local project, on the SSH host for a project there, and in the container for a project in
one. This plan changes that rule. An agent, and everything it runs, must be in a devcontainer
or on a remote system reached over SSH, and never in the local environment. The plan describes
the rule, the checks that stop it being sidestepped, what the user sees, the types and
messages, the security analysis, and the tests. It then splits the work into phases that can
each be reviewed as one pull request.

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
15. [Revision History](#15-revision-history)

---

## 1. Summary

**The rule.** guru starts an agent's process only in a devcontainer or on an SSH host. It never
starts an agent, a command an agent asks for, or an agent's sign-in in the local environment.
No configuration key, project file, command-line option, environment variable, `:` command,
or Cargo feature turns the rule off. In the same way, `StrictHostKeyChecking=yes` cannot be
configured away today.

**What stays.** Design D24 keeps its reason: an agent runs in the project's environment, with
the project root as its working directory, because an agent running elsewhere would see the
wrong file system (design §16.2). What changes is which environments may hold an agent. To use
an agent, the project must be in a devcontainer or on an SSH host.

```text
:Agent new  in a local folder      -> refused; guru offers the project's devcontainer if it has one
:Agent new  in container://...     -> runs if the container is a devcontainer that does not hand
                                      over this machine (some settings are asked about first)
:Agent new  in ssh://...           -> runs if the host is not this machine reached as the same user
                                      and does not share guru's own directories
```

**The local environment is more than `EnvId::Local`.** An agent can reach this machine without
running on it. It can do so through `ssh://localhost`, a home directory shared over NFS, a
forwarded SSH agent, or a container that mounts the user's home or the container engine's
socket. The rule covers these routes as well, or it would protect very little
([§3.1](#31-where-an-agent-reaches-this-machine-today)).

**Defense in depth.** No single mistake starts an agent locally:

1. **Core.** `:Agent new` refuses a local working directory before it creates anything. The
   type of an agent's environment, `AgentHost`, cannot hold the local environment.
2. **ACP service.** The service gets a resolver that never returns the local environment. It
   checks what it resolved again before every spawn, and in release builds too.
3. **Host check.** Before the first agent runs on a connection, the environment reports what it
   is (`HostFacts`). A pure assessment then refuses hosts that are the local environment in
   disguise, and asks about settings that weaken a container's isolation. Refusing is the
   default answer.
4. **No way back.** guru's SSH connections no longer forward the SSH agent, X11, or ports.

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
| R6 | An SSH host that is this machine, reached as the same user, counts as the local environment, and so does a host that shares guru's own directories (configuration, state, runtime) with this machine. |
| R7 | A container counts only if it is a devcontainer. A devcontainer that gives the agent control of this machine counts as the local environment: one that mounts `/`, the home directory, guru's directories, or a container engine's socket. Settings that weaken isolation without handing over control run an agent only once the user confirms them for that container: privileged mode, host namespaces, added capabilities, devices, relaxed security options, and host files outside the project. |
| R8 | An agent on an SSH host cannot reach back to this machine through guru's connection: there is no SSH agent, X11, or port forwarding. |
| R9 | A user in a local project is told how to get an agent, and is offered the project's devcontainer when it has one. |

### 2.3 From AGENTS.md and the design

| ID | Requirement |
|----|-------------|
| R10 | The UI never blocks. Host checks run in services and answer with messages (AGENTS §9). |
| R11 | Input from outside guru, such as `inspect` output and probe output, is checked with `Result` and never with contracts. A contract on the rule's own boundaries is repeated in the function's body, because release builds compile contracts out (AGENTS §7.1, D34). |
| R12 | A key typed for something else never answers the new question. Refusing is its first choice and its default (design §16.4). |
| R13 | No user data is lost. An agent's write through a bind mount never silently overrides unsaved changes in a buffer of the same file opened on this machine (AGENTS §6.1). |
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
| `:Agent new` | [`core/editor/agent.rs`](../src/core/editor/agent.rs): `agent_new` | It builds `StartRequest { env: root.env, root: root.path }` from the tab page's working directory, in any environment. It will refuse a local one first |
| `StartRequest`, `Session` | [`core/agent/protocol.rs`](../src/core/agent/protocol.rs), `core/editor/agent.rs` | `env: EnvId` becomes `env: AgentHost` |
| ACP service | [`acp/service.rs`](../src/acp/service.rs): `AcpService::start`, `Manager::start`, `run_agent`, `run_terminal`, `read_file`, `forward_placed` | It resolves `EnvId`s through `Arc<dyn EnvResolver>`, which [`app/mod.rs`](../src/app/mod.rs) fills with the `EnvRegistry`. It will take an `AgentEnvs` resolver that cannot give the local environment, and will assess the host before spawning |
| Registry | [`app/registry.rs`](../src/app/registry.rs) | `resolve(EnvId::Local)` returns the local environment. Unchanged; the ACP service no longer sees it directly |
| Terminal sign-in | `agent_sign_in` → `start_agent_shell` ([`core/editor/shell.rs`](../src/core/editor/shell.rs)) → `Effect::RunShell` | It runs in the session's environment through the job runner, which also runs `:!` locally. The job will say that an agent asked for it, and the dispatcher will refuse it locally |
| Container environment | [`env/container.rs`](../src/env/container.rs): `parse_inspect`, `verify_mounts` | It reads mounts, user, working directory, home, the first process, and the `devcontainer.metadata` label. It will also read the CLI's labels, `HostConfig` isolation settings, and the container's id |
| SSH environment | [`env/ssh.rs`](../src/env/ssh.rs): the master's arguments | `StrictHostKeyChecking=yes` and keepalives are set. Forwarding follows the user's `ssh_config` (`ForwardAgent`, `ForwardX11`, `LocalForward`, `RemoteForward`, `DynamicForward`). guru will clear all of them, and will probe for shared directories |
| `Environment` trait | [`env/mod.rs`](../src/env/mod.rs) | It gains `agent_host_facts`, whose default fails closed |
| Devcontainer pure side | [`core/devcontainer.rs`](../src/core/devcontainer.rs): `workspace_in_container` (done, devcontainer plan P1) | Used by P5 to open the agent at the right place in the container |
| Devcontainer discovery and question | Devcontainer plan P2 and P3 | Not built yet. P5 here depends on them |
| Random tokens | [`app/askpass.rs`](../src/app/askpass.rs): `random_token` (256 bits, hex) | Shared with the SSH probe |
| Tests | `core/editor/agent_tests.rs` and `acp/tests.rs` use `EnvId::Local`; `tests/pty.rs` (`run_agent_turn`) runs the fake ACP agent locally | They move to container and SSH ids, and to a fake container engine ([§9](#9-test-plan)) |

### 3.1 Where an agent reaches this machine today

| Route | What the agent gets |
|-------|---------------------|
| An agent in a local project | Everything the user has: files, credentials, the SSH agent, and guru's own configuration and trust records |
| Its commands and its terminal sign-in | The same, because they run locally |
| `ssh://localhost`, or a host alias that leads back here | The same, under another name |
| A host that shares the home directory over NFS | Write access to `~/.config/guru/config.toml` (agent and shell commands, mappings) and to the trust records in `$XDG_STATE_HOME/guru`. The agent's commands then run locally when guru next starts |
| A host reached with `ForwardAgent yes` | The user's SSH keys, through the forwarded agent, for any host the user can reach, this machine included |
| `RemoteForward`, `DynamicForward`, `ForwardX11` | Local ports and the X display, from the host |
| A container that mounts a container engine's socket | It can start a container that mounts `/` |
| A container that mounts the home directory or guru's runtime directory | The user's files, the trust records, and the SSH control sockets. Through those sockets it can run commands on every host guru is connected to |
| A privileged container | About the user's own access to the host (AGENTS §4.1) |

---

## 4. User Experience

### 4.1 Where `:Agent new` starts an agent

| Working directory of the tab page | Result |
|-----------------------------------|--------|
| On this machine | Refused at once, and nothing is created. From P5, the project's devcontainer is offered ([§4.2](#42-in-a-local-folder)) |
| `container://{name}/...`, a devcontainer, no findings | The agent starts, as today |
| `container://{name}/...`, a devcontainer, only "ask" findings | One question, then the agent starts or the session fails ([§4.5](#45-in-a-devcontainer)) |
| `container://{name}/...`, a devcontainer with a "refuse" finding, or a container that is not a devcontainer | The session fails, and the transcript names each reason |
| `ssh://{host}/...`, not this machine and no shared directory | The agent starts, as today, over a connection that forwards nothing |
| `ssh://{host}/...`, this machine as the same user, or a shared directory | The session fails, and the transcript says why |
| Unknown (the check could not run) | The session fails with the reason: the check fails closed |

`:Agent restart` and `:Agent toggle` follow the same rules, because they start agents through
the same path. Sessions that already run are not affected by a later change of facts. The
facts are taken again when a connection is made again.

### 4.2 In a local folder

**P1 to P4.** `:Agent new` (and `<Leader>an`, and `:Agent toggle` with no session) shows an
error and creates no session, transcript, or pane:

```text
guru: agents run only in a devcontainer or on an SSH host: open the project with :Container up or :Remote ssh
```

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
| `s` | Runs the devcontainer plan's steps 1 to 4 (§4.3 there): pick a configuration, the trust gate, `devcontainer up`, and opening a tab page at the matching place in the container (`workspace_in_container`). Once that tab page has connected, `:Agent new {name}` runs in it. If the start fails or is refused, the devcontainer plan's messages appear, and no agent starts |

With no configuration, the P1 message is shown. Every part of the question that comes from
outside guru goes through `make_visible`, as in the devcontainer plan (§4.2 there).

### 4.3 In a container that is not a devcontainer

The session fails (pending [D3](#11-decisions)):

```text
container://build-env was not started by the Dev Containers CLI: agents run only in a devcontainer or on an SSH host
```

### 4.4 On an SSH host

The first agent on a connection waits for one probe round trip
([§5.6](#56-ssh-hosts)) while the header shows `starting`. A refused host fails the session
with one of these messages:

```text
ssh://localhost is this machine reached as you, or shares guru's private directory (/run/user/1000/guru): agents do not run in the local environment
ssh://build-01 shares guru's state directory with this machine (/home/me/.local/state/guru): an agent there could change guru's settings and trust records
could not check whether ssh://build-01 is this machine: {reason}
```

guru's SSH connections no longer forward the SSH agent, X11, or ports, whatever `ssh_config`
says ([D4](#11-decisions)). This applies to every connection, so `:!` and `:shell` on a host
also lose a forwarded agent. The help says how to give the host its own keys.

### 4.5 In a devcontainer

**Refused.** The session fails, and the transcript lists each finding:

```text
container://app-dev gives the agent control of this machine:
  - it mounts /home/me (your home directory) at /home/me
  - it mounts /run/user/1000/podman/podman.sock (the container engine's socket)
agents do not run where they can reach this machine
```

**Asked.** One question, queued with the agent's other questions. Like them, it waits for
Normal mode with no keys pending (design §16.4):

```text
container://guru-dev weakens its isolation from this machine:
  - it is privileged
  - it shares the host's network
An agent there may reach this machine with your access.
[R]efuse, (S)tart anyway:
```

| Key | Action |
|-----|--------|
| `r`, `<Esc>`, `<CR>`, `CTRL-C` | The session fails with `refused: container://guru-dev weakens its isolation` |
| `s` | The agent starts. guru remembers the answer for this container, by its id, until guru exits. A container made again under the same name has a new id, so guru asks again. A finding that was not on the list asks again |

### 4.6 Configuration

There are no new keys. `[agents.<name>]` keeps its keys, and stays out of project files. The
presets' install hints change from "where the project is" to "in the devcontainer or on the
SSH host". There is no key that allows local agents. An attempt such as `[agents] local = true`
is already an unknown key and reported as one; a test pins this ([§9](#9-test-plan)).

### 4.7 Messages

| When | Kind | Where | Text |
|------|------|-------|------|
| `:Agent new` locally (P1–P4, or with no configuration) | error | message area | `guru: agents run only in a devcontainer or on an SSH host: open the project with :Container up or :Remote ssh` |
| Not a devcontainer | session fails | transcript | `container://{name} was not started by the Dev Containers CLI: agents run only in a devcontainer or on an SSH host` |
| Same machine over SSH | session fails | transcript | `ssh://{host} is this machine reached as you, or shares guru's private directory ({path}): agents do not run in the local environment` |
| Shared directory | session fails | transcript | `ssh://{host} shares guru's {kind} directory with this machine ({path}): an agent there could change guru's settings and trust records` |
| Refused findings | session fails | transcript | `container://{name} gives the agent control of this machine:` and one line per finding |
| Asked findings | question | message area | [§4.5](#45-in-a-devcontainer) |
| User refused | session fails | transcript | `refused: {host} weakens its isolation` |
| Check failed | session fails | transcript | `could not check whether {host} is this machine: {reason}` or `could not check how container://{name} is isolated: {reason}` |
| A guard below the core caught a local environment (a bug) | session fails, violation logged | transcript | `the agent's environment is not available` |

---

## 5. Design

### 5.1 Overview

```text
 Editor core                            ACP service                          Environment
 -----------                            -----------                          -----------
 :Agent new
   AgentHost::try_from(tab dir env)
     Local -> error, nothing created            (E1)
   AgentCommand::Start{env: AgentHost} --> AgentEnvs::resolve(&host)          (E2, E3)
                                             never Local; checked in the body
                                           env.agent_host_facts(&local) ---> connect; inspect or probe
                                           <-------------------------------- HostFacts (cached
                                                                             per connection)
                                           placement::assess(facts, acks)     (E4)
                                             Refused -> StartFailed{reason}
                                             Ask     -> AgentEvent::HostQuestion
   question; "Start anyway" -> Start{acknowledged} again
                                             Allowed -> run_agent: spawn      (E5)
 terminal/create, allowed -----------> run_terminal through AgentEnvs        (E6)
 terminal sign-in -> Effect::RunShell(origin: Agent) -> dispatcher refuses Local (E7)
 tests/layering.rs: src/acp/ never names the local environment               (E8)
 SSH masters and clients: ForwardAgent=no, ForwardX11=no, ClearAllForwardings=yes (E9)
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
`AgentHost`. Code that needs an `EnvId`, such as locations of agent writes and the clean-start
check, uses `as_env_id()`. Code that could start a process from an `AgentHost` cannot be given
the local environment without a conversion that fails.

### 5.3 Enforcement points

| # | Where | Check | On failure |
|---|-------|-------|------------|
| E1 | `Editor::agent_new` | `AgentHost::try_from(root.env)` | Error message. No session number, buffer, pane, or effect |
| E2 | Types | `StartRequest.env: AgentHost` | Does not compile |
| E3 | `acp::AgentEnvs::resolve(&AgentHost)` | Refuses `EnvId::Local`. Checks that the handle it returns does not report `EnvId::Local`, with an `ensures` contract and the same check in its body | `None`. The start fails with "the agent's environment is not available", and `core::violation::report` logs the violation |
| E4 | `Manager::start`, before spawning | `placement::assess(&facts, &acknowledged)` | `StartFailed`, or `HostQuestion` |
| E5 | `run_agent` | `requires(!env.id().is_local())`, repeated in the body | `SpawnFailed`, logged as a violation |
| E6 | `run_terminal`, `read_file`, `forward_placed` | Go through `AgentEnvs`, like the agent | The request fails with "the environment is not available" |
| E7 | The dispatcher, `Effect::RunShell` | A job whose `origin` is `ShellOrigin::AgentSignIn` must not be local | The job is refused, logged as a violation, and the session's sign-in fails with the error |
| E8 | [`tests/layering.rs`](../tests/layering.rs) | Files under `src/acp/` name neither `LocalEnv`, `EnvRegistry`, nor `EnvId::Local`, also as bare names after a `use` | The test fails |
| E9 | `env/ssh.rs`, `common_args` | Every `ssh` guru runs (the master, `-t` clients, `-O` controls) gets `-o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes`. Options on the command line come before every configuration file, so `ssh_config` cannot turn them back on | Not applicable. A real-program test checks it ([§9](#9-test-plan)) |

The ACP service needs no local environment for anything. Agents' files, commands, and
sign-ins are all in the session's environment, so E3 takes nothing away from it.

### 5.4 Host facts and the assessment

The environment gathers raw facts: `Environment::agent_host_facts`, on the service side. A
pure function in the core decides: `placement::assess`.

```rust
/// What an environment reports about itself before an agent runs there.
pub enum HostFacts {
    /// The machine guru runs on.
    Local,
    /// An SSH host, with the probes of guru's own directories (§5.6).
    Ssh(SshFacts),
    /// A container, from `inspect` (§5.7).
    Container(ContainerFacts),
}
```

- **Default.** The trait's default implementation returns an error (`EnvErrorKind::Other`,
  "cannot tell whether an agent may run here"). An environment that has not implemented the
  method can therefore never hold an agent ([D7](#11-decisions)). `LocalEnv` returns
  `HostFacts::Local`, which `assess` always refuses: that is a third layer under E1 and E3.
- **Caching.** Facts are gathered once per connection and kept with it. When a connection is
  made again, it may lead somewhere else (DNS, a container made again), so the facts are
  gathered again.
- **Local paths.** The app gives the service `LocalDirs`: the canonical home directory;
  guru's configuration, state, runtime, and cache directories; the directory of the SSH control
  sockets (the runtime directory, `$XDG_STATE_HOME/guru/run`, or the private temporary
  directory, as `env/ssh.rs` chooses); and the paths of the container engine's sockets
  ([§5.7](#57-container-findings)). These are read once at startup through `EnvLookup`.
- **The assessment.** `assess(&HostFacts, &LocalDirs, &[Finding]) -> Assessment` returns
  `Allowed`, `Ask(Vec<Finding>)`, or `Refused(PlacementError)`. A refusing finding always
  wins. Asking findings are allowed only if every one of them was acknowledged.

### 5.5 Devcontainer recognition

A container is a devcontainer when it carries a label that the Dev Containers CLI sets on the
containers it creates: `devcontainer.local_folder` or `devcontainer.config_file`. VS Code sets
the same labels. `ContainerSummary.local_folder` already reads the first one from `ps`, and
`parse_inspect` will read both. `devcontainer.metadata` alone does not count, because it is a
label of the image, which every container made from it inherits.

Labels do not prove anything: anyone who can use the engine can set them. They record what the
user meant, and the request names devcontainers. The isolation findings are what protect
([§5.7](#57-container-findings)). `devcontainer.local_folder` also tells which host folder is
the project, so that P4 can tell host mounts of the project from other host mounts.

### 5.6 SSH hosts

**No forwarding (E9).** guru reads files over SFTP and runs processes over the multiplexed
connection, so it never needs forwarding. Clearing it everywhere is simpler than a second,
hardened master for agents, and it keeps one connection per host ([D4](#11-decisions),
[Q6](#12-open-questions-and-later-work)).

**Probes.** Before the first agent on a connection, guru checks whether the host shares guru's
own directories:

1. guru writes a new 256-bit token (`random_token`) to a file that it creates with `O_EXCL`
   and mode 0600 in each of the directories below. It uses the private-file helpers of
   `persist::store` and `app::paths`:
   - the directory of the SSH control sockets: a match means the same machine as the same user
     (or, when that directory is under a shared home, a shared home), and the host could use
     guru's connections to every other host;
   - the state directory: a match means the trust records and approved configurations are
     shared;
   - the configuration directory, if it exists: a match means the settings are shared.
2. guru runs one command on the host through the POSIX wrapper:
   `for f; do cat -- "$f" 2>/dev/null; printf '\n'; done`, with the paths as positional
   parameters. They are never part of the script text (design §10.3). Output is limited to
   `(64 + 1) × 3` bytes.
3. `parse_probe_output` (pure, fuzzed) compares each line with its token. A line equal to the
   token is `Probe::Matched`, and anything else is `Probe::NotMatched`. Output that is too
   long, or that has the wrong number of lines, is an error.
4. guru removes the files whatever the outcome. Files a crash left behind (`.guru-probe-*`)
   are removed at startup.

| Probe outcome | Assessment |
|---------------|------------|
| Control-socket directory matched | Refused: `PlacementError::SameMachine` |
| State or configuration directory matched | Refused: `PlacementError::SharedDirectory` (pending [Q4](#12-open-questions-and-later-work)) |
| A local file could not be written, the command failed to run, the output was malformed, or a local path is not UTF-8 (remote paths must be, design §10.1) | Refused: `PlacementError::Unchecked`. The check fails closed |
| Nothing matched | Allowed |

The probes find directories that the host sees **at the same path** as this machine. A home
directory that is mounted under another path on the host is not found. This is documented as
an accepted risk ([§6.2](#62-what-remains)). The same machine reached as **another** user is
not matched: the probe files are 0600. That is the legitimate pattern of a dedicated, less
privileged agent account, and the help describes it.

### 5.7 Container findings

`parse_inspect` will also read the container's `Id`, its labels, and these `HostConfig` keys,
which Podman and Docker share: `Privileged`, `PidMode`, `NetworkMode`, `IpcMode`, `CapAdd`,
`Devices`, and `SecurityOpt`. An engine omits keys that have their default values, so a
missing key means "not set". A missing `HostConfig` object means guru cannot tell, and the
check fails closed. The container environment resolves each bind mount's source on this
machine (canonical path, and whether it is a socket) when it connects.

| Finding | Tier | Facts |
|---------|------|-------|
| Mounts `/`, the home directory, or a directory that contains either | Refuse | A bind mount's canonical source |
| Mounts one of guru's directories or a directory that contains one (configuration, state, runtime, cache, SSH control sockets) | Refuse | The same |
| Mounts a container engine's socket, or its directory: `$XDG_RUNTIME_DIR/podman/podman.sock`, `/run/podman/podman.sock`, `/var/run/docker.sock`, `/run/docker.sock`, `$XDG_RUNTIME_DIR/docker.sock`, and the Unix paths in `$DOCKER_HOST` and `$CONTAINER_HOST` | Refuse (pending [Q5](#12-open-questions-and-later-work)) | The same |
| Privileged | Ask (pending [Q3](#12-open-questions-and-later-work)) | `Privileged` |
| Shares the host's process, network, or IPC namespace | Ask | `PidMode`, `NetworkMode`, `IpcMode` equal to `host` |
| Added capabilities | Ask | `CapAdd` not empty |
| Host devices | Ask | `Devices` not empty |
| Relaxed confinement: `seccomp=unconfined`, `apparmor=unconfined`, `label=disable` (or `label:disable`) | Ask | `SecurityOpt` |
| Mounts host files outside the project folder (`devcontainer.local_folder`). The finding names `~/.ssh` and the SSH agent's socket as credentials | Ask | Bind mounts. Named volumes are not host files and do not count |

Mount sources are compared with this machine's paths even when guru cannot verify the mounts:
remote engines, engines in a virtual machine, and rootful engines. The comparison can then
refuse a container that is in fact safe, but it never lets an unsafe one through. The message
says what matched, so the user can see why.

### 5.8 The question and acknowledgements

- The service sends `AgentEvent::HostQuestion { session, host, container_id, findings }`. The
  core queues `Question::Host` in `agents.questions`, which are asked one at a time in Normal
  mode, so no typed key answers them (R12).
- "Start anyway" records `(container_id, findings)` in `Agents.acknowledged` for this session
  of guru. It then sends `AgentCommand::Start` again with
  `StartRequest.acknowledged = findings`.
- The service gathers the facts again (they are cached, so no new process runs) and assesses
  them with the acknowledgements. A finding that was not acknowledged asks again. A refusing
  finding can never be acknowledged: `assess` ignores acknowledgements for that tier, and a
  contract states this ([§5.12](#512-contracts)).
- Later sessions in the same container, and `:Agent restart`, send the remembered
  acknowledgements with their `Start`, so guru does not ask again.
- If the session is stopped while the question waits, the question is dropped, as other agent
  questions are (design §16.6).

### 5.9 From a local project to its devcontainer (P5)

This phase reuses the devcontainer plan:

1. `agent_new` in a local working directory sends `Effect::FindDevcontainer` (devcontainer plan
   P2), with `Pending::Agent { name }`.
2. If no configuration is found, the P1 error is shown. If one is found, the question of
   [§4.2](#42-in-a-local-folder) is asked.
3. "Start" runs the devcontainer plan's flow (§4.3 there, with trust first). The trust question
   matters here as well: `devcontainer up` runs `initializeCommand` on this machine. That is
   the project's code and not the agent's, and it is gated as it is today.
4. When the new tab page has connected, the pending `:Agent new {name}` runs in it. It then
   passes E1, because the working directory is the container's, and the rest of the checks.

### 5.10 Buffers on both sides of a bind mount (P6)

After P5, a user can have `src/lib.rs` open twice: as `/home/me/src/app/src/lib.rs` in the
first tab page, and as `container://app/workspaces/app/src/lib.rs` in the agent's tab page.
The clean-start check and the unsaved-changes question of design §16.5 look only at buffers in
the session's environment. An agent's write through the mount would then go to disk under a
local buffer with unsaved changes. guru would warn on `checktime` (W12), so no text is lost,
but the agent's turn would not have started clean.

P6 closes the gap:

- `EnvInfo` (sent with `EnvState::Connected`) gains `mounts: Vec<MountMap>`. These are the
  **verified** bind mounts, each a pair of a local path and a container path. Unverified mounts
  are left out, because their host paths may not be this machine's.
- The clean-start check also counts local buffers under the mapped project root.
- Before an agent's write to container path `P`, guru maps `P` to local path `H`. If a local
  buffer of `H` has unsaved changes, guru asks the existing "which version to keep" question.
- After the write, and after a reject, the local buffer is reloaded through the file watcher,
  as for any outside change.

### 5.11 Types and messages

New public items, all needing approval (AGENTS §5.2), in `core::agent::placement` unless noted:

```rust
/// An environment that may hold an agent: an SSH host or a container, never the local machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentHost(EnvId);
impl TryFrom<EnvId> for AgentHost { type Error = PlacementError; /* Local -> Err */ }
impl AgentHost { pub fn as_env_id(&self) -> &EnvId; }
impl fmt::Display for AgentHost { /* ssh://… or container://… */ }

/// What an environment reports before an agent runs there (§5.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFacts { Local, Ssh(SshFacts), Container(ContainerFacts) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshFacts { pub control_dir: Probe, pub state_dir: Probe, pub config_dir: Option<Probe> }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe { Matched, NotMatched }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerFacts {
    pub id: String,
    pub devcontainer: bool,
    pub project: Option<EnvPath>,      // devcontainer.local_folder, on this machine
    pub isolation: Isolation,          // HostConfig settings of §5.7
    pub mounts: Vec<HostMount>,        // canonical local source, destination, socket or not
}

/// One reason a container is refused or asked about (§5.7).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Finding { /* MountsRootOrHome, MountsGuruDir, MountsEngineSocket, Privileged,
                      HostNamespace(Namespace), CapAdd(Vec<String>), Devices,
                      Unconfined(String), HostFiles { source, destination, credential } */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier { Refuse, Ask }
impl Finding { pub fn tier(&self) -> Tier; }

/// guru's own directories on this machine, and the engines' sockets (§5.4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalDirs { /* home, config, state, runtime, cache, control, engine_sockets */ }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assessment { Allowed, Ask(Vec<Finding>), Refused(PlacementError) }

pub fn assess(facts: &HostFacts, local: &LocalDirs, acknowledged: &[Finding]) -> Assessment;
pub fn parse_probe_output(output: &[u8], probes: usize) -> Result<Vec<String>, ProbeError>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlacementError { /* §5.13 */ }
```

Changed public items:

| Item | Change |
|------|--------|
| `core::agent::protocol::StartRequest` | `env: EnvId` becomes `env: AgentHost`. It gains `acknowledged: Vec<Finding>` |
| `core::agent::protocol::AgentEvent` | It gains `HostQuestion { session, host: AgentHost, container_id: String, findings: Vec<Finding> }` |
| `env::Environment` | It gains `fn agent_host_facts<'a>(&'a self, local: &'a LocalDirs) -> BoxFuture<'a, Result<HostFacts, EnvError>>`, with the fail-closed default. It is implemented for `LocalEnv`, `SshEnv`, `ContainerEnv`, and `MemoryEnv` (`MemoryEnv::set_host_facts`) |
| `env::EnvHandle` | Gains a facade method with the contracts of [§5.12](#512-contracts) |
| `acp::AcpService::start` | It takes `AgentEnvs` (a new public resolver type in `acp`, built from any `EnvResolver`) and `LocalDirs` instead of `Arc<dyn EnvResolver>` |
| The shell job of `Effect::RunShell` | It gains `origin: ShellOrigin` (`User`, `AgentSignIn`) |
| `core::remote::EnvInfo` (P6) | It gains `mounts: Vec<MountMap>` |

The crate is at 0.1.2 (`Cargo.toml`). These changes break the public API, so the release that
carries them is 0.2.0.

### 5.12 Contracts

| Function | Contract | In the body (release builds) |
|----------|----------|------------------------------|
| `AgentHost::try_from` | None: the working directory is input | Returns `PlacementError::Local` |
| `AgentEnvs::resolve` | `ensures(ret.as_ref().is_none_or(\|e\| !e.id().is_local()), "an agent's environment is never the local one")` | The same check; on violation, `violation::report` and `None` |
| `run_agent` | `requires(!env.id().is_local(), "an agent never runs in the local environment")` | The same check; `SpawnFailed` and `violation::report` |
| `placement::assess` | `ensures(matches!(facts, HostFacts::Local) -> matches!(ret, Assessment::Refused(_)), "the local environment is always refused")`; `ensures(matches!(ret, Assessment::Allowed) -> no refusing finding in facts, "a refusing finding is never allowed")` | Not needed: the function is total and pure |
| The dispatcher's function that starts shell jobs | `requires((job.origin == ShellOrigin::AgentSignIn) -> !job.env.is_local(), "an agent's sign-in never runs in the local environment")` | The same check; the job is refused and the violation logged |

Each new `requires` gets a case in
[`tests/release_contracts.rs`](../tests/release_contracts.rs), which checks that a release
build refuses and logs instead of spawning.

### 5.13 Errors

`PlacementError` and `ProbeError` are `thiserror` enums. Each becomes a variant of
`guru::Error` with `#[from]`, as `DevcontainerParseError` did in devcontainer plan P1, so that
[`tests/error_types.rs`](../tests/error_types.rs) accepts them. `AgentEvent::StartFailed`
carries the message as text, as it does today. `PlacementError` has these variants:

| Variant | Data |
|---------|------|
| `Local` | The working directory |
| `NotDevcontainer` | The container's name |
| `SameMachine` | The host |
| `SharedDirectory` | The host, which directory (`config`, `state`), and its path |
| `GivesControl` | The host and the refusing findings |
| `Refused` | The host and the findings the user refused |
| `Unchecked` | The host and why the check could not run |

`ProbeError` covers malformed probe output: too long, the wrong number of lines, or not UTF-8.
Messages follow AGENTS §6.1: lowercase, no trailing punctuation, and they name the host or
directory. Outside text, such as container names, paths from `inspect`, and capability names,
goes through `make_visible` before it is shown.

---

## 6. Security

### 6.1 Threats and mitigations

| Threat | Mitigation | Evidence (planned tests) |
|--------|------------|--------------------------|
| An agent starts in a local project | E1, E2, E3, E5, and `HostFacts::Local` | `core/editor/agent_tests.rs::agent_new_in_a_local_directory_is_refused_and_starts_nothing`; `acp/tests.rs::a_resolver_that_gives_the_local_environment_starts_no_agent`; `placement.rs::the_local_environment_is_always_refused`; `tests/pty.rs::an_agent_is_never_started_in_a_local_folder` |
| A bug passes the local environment below the core | E3 and E5 check in the body as well; E8 keeps the service from naming it | `tests/release_contracts.rs::a_local_environment_given_to_the_acp_service_is_refused_and_logged`; `tests/layering.rs` |
| An agent's command or sign-in runs locally | E6 and E7 | `acp/tests.rs::terminals_run_only_in_the_agents_environment`; `app/dispatch.rs::an_agent_sign_in_job_is_never_run_locally` |
| A configuration or build turns the rule off | There is no key or option, and no test hook: tests use a fake engine instead of a bypass (D2) | `config` test: `agent_keys_cannot_choose_where_an_agent_runs` |
| `ssh://localhost` as the same user | Control-socket directory probe | `tests/remote.rs::an_agent_on_the_test_sshd_is_refused_as_this_machine` (the test's `sshd` is this machine, as the same user); `env/ssh.rs` tests with a fake `ssh` |
| A home directory shared over NFS | State and configuration directory probes | `env/ssh.rs::a_host_that_reads_the_state_token_shares_the_state_directory`; `placement.rs::a_shared_state_directory_is_refused` |
| A forwarded SSH agent or forwarded ports | E9 | `env/ssh.rs::every_ssh_command_clears_forwarding`; `tests/remote.rs::commands_on_the_host_see_no_forwarded_agent` (its `ssh_config` sets `ForwardAgent yes`) |
| A container that hands over this machine | Refusing findings | `placement.rs` table tests for each finding; `env/container.rs::inspect_reads_isolation_settings_and_labels` |
| A container that weakens isolation | Asking findings, refusing first, remembered by container id | `agent_tests.rs::a_privileged_devcontainer_is_asked_about_with_refuse_first`, `::an_answer_is_remembered_for_the_container_and_not_for_its_successor`, `::a_new_finding_asks_again` |
| A hostile container name, path, or capability in the question | `make_visible` on every outside part | `agent_tests.rs::host_questions_show_outside_text_visibly` |
| Crafted `inspect` or probe output | Bounded reads, `Result` parsing, fuzz targets | `tests/fuzz.rs::fuzz_container_inspect`, `::fuzz_probe_output` |
| Probe files left behind or read by others | `O_EXCL`, 0600, private directories owned by the user, removed after use and at startup | `app/paths.rs` and `env/ssh.rs` tests |

### 6.2 What remains

These are accepted risks, to be listed in the security review once the plan is built:

- **The user's answers.** A user who answers "Start anyway" for a privileged container gives
  the agent about their own access to the host (AGENTS §4.1). guru asks, with refusing first,
  but cannot judge the answer.
- **The host the user chose.** An agent on an SSH host can reach whatever that host can reach:
  other machines on its network, and this machine through any service it exposes there. guru
  protects this machine's files, credentials, and guru's own connections, not the network.
- **Probes see paths, not file systems.** A directory of this machine that the host sees under
  another path is not found ([§5.6](#56-ssh-hosts)).
- **Labels can be set by anyone with the engine.** They are the user's own engine and
  containers. The findings are what protect.
- **Container escapes.** Kernel or runtime vulnerabilities that break out of a container are
  out of scope, as they are for devcontainers in general.
- **What is inside the devcontainer.** Credentials that the user installs in the devcontainer
  or on the host, such as provider keys and Git tokens, are the agent's to use. That is how
  agents sign in today (design Q2).

---

## 7. Responsiveness and Performance

- **No new process for containers.** The container's facts come from the `inspect` that
  already runs on connect, plus a canonical path and a `stat` per bind mount on this machine.
- **One round trip for SSH.** The probe runs once per connection, and only when an agent
  starts. Users who never start an agent pay nothing.
- **Nothing waits on the UI thread.** Facts and the assessment run in the ACP service's tasks.
  The question uses the existing agent question queue. The header shows `starting` meanwhile,
  as it does today while the process starts.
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

- `core::agent::placement` with `AgentHost`, `PlacementError`, and `HostFacts::Local`.
- `StartRequest.env`, `Session.env`, and `Agent.env` become `AgentHost`. `agent_new` refuses
  locally before it creates anything (E1).
- `AgentEnvs` (E3), and the checks in `run_agent` (E5), `run_terminal`, `read_file`, and
  `forward_placed` (E6). `AcpService::start` takes `AgentEnvs`, and `app/mod.rs` builds it from
  the registry.
- `ShellOrigin` on shell jobs and the dispatcher's guard (E7). The layering rule (E8).
- Tests move: `agent_tests.rs` and `acp/tests.rs` use `container://test` or `ssh://test`
  ids with `MemoryEnv::with_id`. The agent tests in `tests/pty.rs` run guru with
  `[container] engine` set to a fake engine script (like `fake_engine_inspecting` in
  `env/container.rs`) whose `exec` runs the fake agent on this machine, and open the file as
  `container://fake/…`. `tests/remote_matrix.rs` gains an agent scenario: refused on the local
  row, run on the SSH and container rows.
- Release-contract cases. The help, README, and AGENTS updates for the rule
  ([§10](#10-documentation)).
- **Exit:** no path from any command starts an agent, an agent's command, or an agent's sign-in
  in `EnvId::Local`; every test that used to run an agent locally runs it in a fake container.

### P2 Devcontainers only (S)

- `parse_inspect` reads `Id` and the CLI's labels. `ContainerFacts { id, devcontainer,
  project }`, and the `agent_host_facts` method on the trait, with the fail-closed default,
  `LocalEnv`, `ContainerEnv`, and `MemoryEnv::set_host_facts`.
- `assess` refuses `NotDevcontainer` (pending D3).
- The fake engine of the pty tests prints the CLI's labels and an empty `HostConfig` object
  from `inspect`, so that its container counts as a devcontainer with no findings.
- The `fuzz_container_inspect` target.
- **Exit:** an agent starts in a container only if the container carries the CLI's labels.

### P3 SSH hosts (M)

- E9 in `common_args`. `SshEnv::agent_host_facts` with the three probes, `parse_probe_output`,
  the cleanup of stale probe files, the sharing of `random_token`, and `LocalDirs` from
  `app::paths`.
- The `fuzz_probe_output` target. The real-program tests in `tests/remote.rs`: the loopback
  refusal on the test's own `sshd`, and no forwarded agent with `ForwardAgent yes` in the
  test's `ssh_config`.
- The help for `:Remote` and agents on hosts: forwarding is off, and a dedicated account
  is the way to run an agent on this machine's hardware.
- **Exit:** an agent is refused on a host that is this machine as the same user, or that
  shares guru's state or configuration, and no guru connection forwards anything.

### P4 Container findings (M)

- `parse_inspect` reads `HostConfig`. The container environment resolves mount sources on this
  machine. `Finding`, `Tier`, and `assess` for containers.
- `AgentEvent::HostQuestion`, `Question::Host`, acknowledgements, and `StartRequest.acknowledged`.
- The real-program tests in `tests/remote.rs` with Podman: a privileged container is asked
  about, a container with the home directory mounted is refused, and a plain devcontainer
  starts.
- **Exit:** every finding of [§5.7](#57-container-findings) is refused or asked about as
  listed, with tests for each.

### P5 From a local project to its devcontainer (M, after devcontainer plan P3)

- `Pending::Agent`, the question of [§4.2](#42-in-a-local-folder), and the chain into the
  devcontainer plan's start flow and `:Agent new` in the new tab page.
- A pty test with the fake engine and a fake `devcontainer` script.
- **Exit:** `:Agent new` in a local project with a devcontainer configuration ends with the
  agent running in the container, after the trust question.

### P6 Buffers on both sides of a bind mount (M)

- `EnvInfo.mounts`, the mapped clean-start check, and the mapped unsaved-changes question
  ([§5.10](#510-buffers-on-both-sides-of-a-bind-mount-p6)).
- **Exit:** an agent's write through a mount asks first when a local buffer of the same file
  has unsaved changes.

---

## 9. Test Plan

| Level | Tests |
|-------|-------|
| Pure (`core/agent/placement.rs`) | `AgentHost` refuses `Local` and accepts SSH and container ids; `assess` over a table of facts covering every finding, both tiers, acknowledgements (partial, stale, refusing ones ignored), the local environment, and checks that could not run; `parse_probe_output` on good, short, long, and non-UTF-8 output |
| Core (`core/editor/agent_tests.rs`) | Local refusal creates nothing and sends no effect; the question's order, default, and keys; acknowledgements remembered by container id; a stopped session drops its question; outside text shown visibly; restart sends the remembered acknowledgements |
| Service (`acp/tests.rs`) | `AgentEnvs` never gives the local environment, even from a resolver that does; refused facts start no process (the `MemoryEnv` records spawns); asked facts send `HostQuestion` and spawn only with acknowledgements; terminals and reads use the session's host |
| Environments | `env/container.rs`: isolation settings, labels, and id read from both engines' `inspect` shapes; a missing `HostConfig` fails closed. `env/ssh.rs`: forwarding options on every command; the probe command passes paths as positional parameters; matching, non-matching, failing, and cleanup, with a fake `ssh` |
| App | `app/dispatch.rs`: an agent sign-in job in the local environment is refused and logged; `app/paths.rs`: `LocalDirs` from an injected `EnvLookup` |
| Configuration | No `[agents]` key chooses where an agent runs; unknown keys are reported |
| Layering | `tests/layering.rs`: `src/acp/` names neither `LocalEnv`, `EnvRegistry`, nor `EnvId::Local` |
| Release contracts | Each new `requires`: refused and logged, never spawned |
| Fuzz | `fuzz_container_inspect`, `fuzz_probe_output` |
| End to end (`tests/pty.rs`) | The existing agent tests through a fake container engine; `:Agent new` in a local folder shows the message and the fake agent never starts (it would write a marker file); P5's offer, start, and agent |
| Matrix (`tests/remote_matrix.rs`) | A new agent scenario: refused on the local row, run on the SSH and container rows |
| Real programs (ignored by default; `remote` CI job) | Loopback refusal on the test `sshd`; no forwarded agent over guru's master; Podman: privileged asked, home mount refused, plain devcontainer started; Docker shapes where CI has Docker |

The fake container engine and `MemoryEnv` facts stand in for real containers, so the default
suite stays hermetic (AGENTS §13). No test needs a bypass of the rule ([D2](#11-decisions)).

---

## 10. Documentation

| Document | Change |
|----------|--------|
| [`runtime/doc/agent.md`](../runtime/doc/agent.md) | `:Agent new` (where agents run); the presets' install text; a new section `{#agent-hosts}` with the rule, the checks, the question, and the move from a local project to its devcontainer |
| [`runtime/doc/remote.md`](../runtime/doc/remote.md) | SSH connections forward nothing; agents on hosts and the probes; a dedicated account |
| [`README.md`](../README.md) | The agent paragraph: agents run in the project's devcontainer or on an SSH host |
| [`AGENTS.md`](../AGENTS.md) | §2.4 (agents run in a devcontainer or on an SSH host), §8.2 (the new layering rule), §13 (pty agent tests through a fake engine; `MemoryEnv::set_host_facts`) |
| Design | D24 revised, and a new decision D42 recording the rule; §16.2, §16.6, §10.3 (forwarding), and §21. Alternatively a design note, if `designs/completed/` stays frozen ([Q7](#12-open-questions-and-later-work)) |
| Security review | The agent rows of §1, and §7's accepted risks ([§6.2](#62-what-remains)) |
| Module docs | `core/agent/mod.rs`, `core/agent/config.rs`, `core/editor/agent.rs`, and `acp/mod.rs` describe agents as running in the project's environment; they say where agents may run |

---

## 11. Decisions

All are proposed and wait for the maintainer.

| # | Decision | Proposal | Why |
|---|----------|----------|-----|
| D1 | The local environment when guru itself runs in a container | Still refused: `EnvId::Local` never holds an agent | Telling "inside a container" apart is a guess. More importantly, an agent there shares guru's own configuration, trust records, and SSH control sockets, and can change how guru behaves. In this repository's devcontainer, agents can still run in a nested Podman devcontainer or on a host (Q1) |
| D2 | A bypass for tests | None, not even with `test-util`: tests run agents through a fake container engine | `--all-features` builds `test-util` into the binary, and a hook there is a bypass anyone can build |
| D3 | Which containers count | Only devcontainers, recognized by the CLI's labels | The request names devcontainers. The findings protect either way, so broadening later is safe (Q2) |
| D4 | Forwarding | Cleared on every `ssh` guru runs, not only for agents | guru never needs forwarding. One master per host stays. `:!` loses a forwarded agent, and the help says so (Q6) |
| D5 | SSH probes | Three token probes; refuse a match; fail closed when the check cannot run | Tests the dangerous capability directly (reading guru's private files) and works on any POSIX host |
| D6 | Container findings | Two tiers as in §5.7; answers remembered by container id for the session of guru | Refuse what hands over control; ask about what weakens isolation, which this repository's own devcontainer does (privileged) |
| D7 | Host facts on the `Environment` trait | A new method whose default fails closed | A new environment type can never hold an agent until it says what it is |
| D8 | A local project with a devcontainer | Offer to start it and run the agent there (P5), never start it silently | Starting a devcontainer runs project code locally (`initializeCommand`) and needs trust |
| D9 | Buffers across a bind mount | Map verified mounts for the clean-start and unsaved-changes checks (P6) | The P5 flow makes two buffers of one file likely; no user data may be lost |
| D10 | Design D24 | Keep it (agents run in the project's environment) and add D42: that environment must be a devcontainer or an SSH host, and the checks of this plan apply | The reason for D24, the agent seeing the project's file system, still holds |

**Approvals needed:** the public items of [§5.11](#511-types-and-messages), including the
change to the `Environment` trait; D4, which changes the behavior of every SSH connection; and
D1, which leaves users who run guru inside a container without agents in that container. No
new dependency, no `unsafe`, and no deviation from Vim.

---

## 12. Open Questions and Later Work

| # | Question | Recommendation |
|---|----------|----------------|
| Q1 | Should guru allow local agents when it runs inside a container (the alternative to D1)? | No (D1) |
| Q2 | Should any container that passes the findings count, not only devcontainers (D3)? | Not now. Revisit after P4, since the findings would protect plain containers equally |
| Q3 | Should privileged containers be refused outright instead of asked about? That would rule out agents in this repository's own devcontainer, except in a nested one | Ask (D6), because that devcontainer is privileged on purpose (nested Podman) |
| Q4 | Should a shared state or configuration directory (NFS homes on clusters) be asked about instead of refused? | Refuse: the agent could change guru's settings and trust and run code locally at the next start |
| Q5 | Should an engine socket be asked about instead of refused, for "Docker outside of Docker" devcontainers? | Refuse: the socket starts containers that mount `/` |
| Q6 | Clear forwarding on every connection (D4), or run a second, hardened master only for agents? | Every connection: simpler, and guru needs no forwarding |
| Q7 | Where should the design be recorded: update the documents in `designs/completed/` or add a design note? (The devcontainer plan asks the same, its Q4.) | One answer for both plans |
| Q8 | *(Settled on 2026-12-31: the plan follows the convention of AGENTS §3, `<topic>_<YYYY-MM-DD>.md`, and is named `agent-protection_2026-12-31.md`.)* | — |

**Later work:** a container per agent session that guru starts itself from the project's
devcontainer image, with only the project mounted; network egress rules for agent containers;
devcontainers of projects on SSH hosts (with the devcontainer plan).

---

## 13. Requirements Traceability

| Requirement | Phases | Main tests |
|-------------|--------|------------|
| R1 Devcontainer or SSH | P1, P2 | `agent_new_in_a_local_directory_is_refused_and_starts_nothing`; the pty agent tests through the fake engine; the matrix's SSH and container rows |
| R2 Never local | P1 | E1–E8 tests; `the_local_environment_is_always_refused`; release-contract cases |
| R3 Commands and sign-in | P1 | `terminals_run_only_in_the_agents_environment`, `an_agent_sign_in_job_is_never_run_locally` |
| R4 Nothing turns it off | P1 | `agent_keys_cannot_choose_where_an_agent_runs`; no `test-util` override (D2) |
| R5 Layers | P1 | `a_resolver_that_gives_the_local_environment_starts_no_agent`; `tests/layering.rs` |
| R6 Same machine, shared directories | P3 | `an_agent_on_the_test_sshd_is_refused_as_this_machine`, `a_host_that_reads_the_state_token_shares_the_state_directory` |
| R7 Devcontainers and isolation | P2, P4 | `placement.rs` finding table; `a_privileged_devcontainer_is_asked_about_with_refuse_first`; Podman tests |
| R8 No forwarding | P3 | `every_ssh_command_clears_forwarding`, `commands_on_the_host_see_no_forwarded_agent` |
| R9 Guidance in local projects | P1, P5 | The local message test; P5's pty test |
| R10 UI never blocks | P2–P4 | Facts in service tasks; the header's `starting` while they run |
| R11 `Result` for input, checks in bodies | P1–P4 | Release-contract cases; parsers return `Result` |
| R12 Safe question | P4, P5 | Question order and default tests; questions wait for Normal mode |
| R13 No data lost | P6 | The mapped clean-start and unsaved-changes tests |
| R14 Fuzz targets | P2, P3 | `fuzz_container_inspect`, `fuzz_probe_output` |
| R15 Documentation | P1, P3, P5 | Review of [§10](#10-documentation) |

---

## 14. Risks

| Risk | Mitigation |
|------|------------|
| Users of local agents lose them on upgrade | The message names the way forward, P5 offers the devcontainer, and the release notes and help explain why. The 0.2.0 version marks the change |
| Podman and Docker report `HostConfig` differently, or change it | Missing keys mean "not set", and a missing object fails closed. The real-program tests run both shapes, and the fuzz target covers malformed output |
| Comparing mount sources with local paths refuses a safe container on a remote engine | The message says what matched. Q2 and later work (a container per session) offer ways out |
| Clearing forwarding breaks a user's `git push` from `:!` on a host | The help explains how to give the host its own keys. Q6 records the alternative |
| Probes leave files after a crash | Unique names, 0600, removed at startup |
| The question becomes routine and users always answer "Start anyway" | Asked once per container per session, with the findings named. Refusing findings cannot be answered away |
| P5 depends on the devcontainer plan | P1 to P4 stand alone; until P5, the message tells users to run `:Container up` |

---

## 15. Revision History

| Date | Change |
|------|--------|
| 2026-12-31 | First draft. |
| 2026-12-31 | Renamed from `agent-protection.md` to follow the naming convention (Q8 settled). |
