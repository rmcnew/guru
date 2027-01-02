# guru: More Agents Plan

| | |
|---|---|
| **Status** | In progress. P3 is done; P2, P4, P5, and P6 are built (2027-01-01), with each preset's command and sign-in as its provider documents them. Still to do: P1's checks against the real programs, the maintainer's review of the providers' terms recorded in [§4.5](#45-terms-for-third-party-clients-p0) (D19), and P7's manual check of every preset |
| **Date** | 2027-01-01 |
| **Feature** | No default agent; presets for OpenAI Codex, GitHub Copilot, and Moonshot AI's Kimi; OpenRouter as a source of models for agents; several agents at work in one project |
| **Builds on** | Design §16 and §17.2 of the [initial design](../designs/completed/initial_design_2026-12-13.md); [plan agent-protection](completed/agent-protection_2026-12-31.md); [AGENTS.md §2.3](../AGENTS.md#23-new-features-beyond-vim) |
| **Related documents** | [AGENTS.md](../AGENTS.md), [rust-instructions.md](../rust-instructions.md), [security review](../designs/completed/security_review_2026-12-25.md), the help pages `runtime/doc/agent.md` and `runtime/doc/lsp.md`, and the providers' documents in [Appendix A](#appendix-a-sources) |

This plan changes how guru starts AI agents and adds agents to the ones it knows. `:Agent new`
stops choosing an agent when none is named. Presets are added for OpenAI's Codex, GitHub's
Copilot CLI, and Moonshot AI's Kimi Code CLI, and OpenRouter becomes a place that an agent's
models can come from. Sessions of several agents already run side by side, but guru treats them
as if only one were at work; the plan closes the gaps that appear when two agents work in one
project. It describes what the user sees, the configuration, the changes to the core, the
security rules, and the tests, and splits the work into phases that can each be reviewed as one
pull request. The facts about each provider were checked on 2027-01-01 from the sources in
[Appendix A](#appendix-a-sources); phase P1 checks them against the real programs before any
preset is written. A review of the plan ([Plan Review](#plan-review-2027-01-01)) found gaps,
among them that an agent's variables reach an SSH host on a command line; this revision closes
them, and [Responses to the Review](#responses-to-the-review) says where the plan now answers
each finding.

---

## Table of Contents

1. [Summary](#1-summary)
2. [Requirements](#2-requirements)
3. [What Exists Today](#3-what-exists-today)
4. [The Providers](#4-the-providers)
5. [User Experience](#5-user-experience)
6. [Design](#6-design)
7. [Security](#7-security)
8. [Phases](#8-phases)
9. [Test Plan](#9-test-plan)
10. [Documentation](#10-documentation)
11. [Decisions](#11-decisions)
12. [Open Questions and Later Work](#12-open-questions-and-later-work)
13. [Requirements Traceability](#13-requirements-traceability)
14. [Risks](#14-risks)
15. [Revision History](#15-revision-history)

[Appendix A. Sources](#appendix-a-sources)

[Plan Review (2027-01-01)](#plan-review-2027-01-01), and the
[Responses to the Review](#responses-to-the-review)

---

## 1. Summary

guru is an Agent Client Protocol (ACP) client. It starts an agent's program in the project's
container or on its SSH host, never on the user's machine, and talks to it over standard input
and output; the agent brings its own models, credentials, and tools. Adding an agent is
therefore mostly configuration: a preset that names the program, how to install it, and how to
sign in to it.

- **No default agent.** `:Agent new` needs the name of an agent. `<Leader>an`, `:Agent agents`,
  and `:Agent toggle` without a session open a picker of the agents instead of starting Claude.
- **Three new agents.** `codex` runs `codex-acp`, OpenAI's Codex behind the ACP adapter;
  `copilot` runs `copilot --acp --stdio`, GitHub Copilot CLI's own ACP server; `kimi` runs
  `kimi acp`, Moonshot AI's Kimi Code CLI. Each comes with its install hint and its way of
  signing in, and `:Agent login` runs an agent's sign-in program in its terminal. A sign-in
  that fails starts nothing again.
- **OpenRouter.** OpenRouter is a gateway to models, not an agent. `[gateways.openrouter]`
  holds its key, and an agent with `gateway = "openrouter"` gets the environment variables that
  point its program at OpenRouter, with the `model` it names. The preset `openrouter` is the
  Claude adapter pointed at OpenRouter.
- **Keys off command lines.** On an SSH host, a program's environment variables reach it on its
  standard input before it starts, as they reach a container's through the engine's
  environment, so that no key is on a command line that other users of the host can read.
- **Several agents in one project.** Each tab page's pane shows its own session, `:Agent show`
  takes an agent's name, the header says which other sessions wait for the user, a turn that
  ends out of sight says so, and guru notes turns that overlap. Writes of two agents to one file
  are kept apart: an unsaved change belongs to the session that made it only until the user edits
  the buffer, a write waits for another session's save of the same file, and every question and
  review tab page names the session it is about.

After the decisions (P0), the work is seven phases: checking the agents themselves (P1), no
default agent (P2), variables off the SSH command line (P3), configuration (P4), the new presets
and signing in (P5), several agents in one project (P6), and finishing (P7).

---

## 2. Requirements

### 2.1 From the request

| # | Requirement |
|---|---|
| R1 | No default agent: `:Agent new` requires the name of an agent |
| R2 | Support for OpenAI Codex agents |
| R3 | Support for GitHub Copilot agents |
| R4 | Support for Moonshot AI Kimi agents |
| R5 | More than one agent provider can be used in a given project |
| R6 | Support for OpenRouter ([openrouter.ai](https://openrouter.ai/)) |

### 2.2 From AGENTS.md and the design

| # | Requirement | Source |
|---|---|---|
| R7 | Agents run only in a container or on an SSH host, after the host check; no preset, key, or sign-in runs anything on the user's machine | Plan agent-protection; design §16.2 |
| R8 | guru installs no agent and calls no model itself; the agent's program does both | Design §16.1 |
| R9 | Credentials come from the user's configuration or from where the agent runs, are never shown, logged, or put on a command line, and a project's configuration cannot set them | AGENTS §11; design §21 |
| R10 | A provider's terms allow third-party ACP clients before guru ships its preset | Design §16.1 and §26 (the check of Antigravity's terms) |
| R11 | The core stays pure; tests need no real agent, account, or network | AGENTS §8.2, §13 |
| R12 | Agents ask before they act, and guru asks the user; no preset turns that off | AGENTS §11; design §16.3 |
| R13 | The help, the README, AGENTS.md, and the design describe the feature as built | AGENTS §14, §18 |

### 2.3 Not in scope

- guru calling a model API itself, or holding a conversation without an agent.
- Installing agents, or downloading them when they start (D3).
- Presets for other ACP agents, such as Goose or OpenCode ([Q3](#12-open-questions-and-later-work)).
- Gateways other than OpenRouter ([Q2](#12-open-questions-and-later-work)).
- Two sessions shown side by side in one tab page ([Q1](#12-open-questions-and-later-work)).
- Keeping sessions across restarts of guru: sessions end when guru exits, as today.
- Agents in a project's configuration: `.guru/config.toml` still cannot set `[agents]`, and it
  cannot set `[gateways]` either.
- Variables for commands given the terminal on an SSH host (`:!`, and sign-in programs): `ssh
  -t` could carry them only on its command line, so they still get none
  ([Q9](#12-open-questions-and-later-work)).

---

## 3. What Exists Today

### 3.1 Pieces the feature uses

| Piece | Where | What the feature uses |
|---|---|---|
| Presets and `[agents.<name>]` | `presets`, `AgentConfig`, `AgentOverride`, `AgentsConfig` in `core/agent/config.rs`; `config/agents.rs` | Two presets, `antigravity` (`agy acp`) and `claude` (`claude-agent-acp`); a table changes a preset field by field or adds an agent. New presets are rows; new keys are fields |
| Starting a session | `agent_new` and `ex_agent` in `core/editor/agent.rs`; `AgentHost` in `core/agent/placement.rs`; `run_agent` in `acp/service.rs` | Refuses a local working directory before it makes anything, then starts the program through `AgentEnvs` after the host check |
| Processes in remote environments | `posix::wrapped` and `posix::wrapped_inheriting` in `env/posix.rs`; `SshEnv::spawn_process` in `env/ssh.rs`; `ContainerEnv` in `env/container.rs` | A wrapper script sets the working directory and variables, then runs the program. In a container the variables come from the engine's environment (`-e NAME`, review M8 H-5); on an SSH host they are the wrapper's arguments |
| Signing in | `Question::SignIn`, `agent_sign_in`, `agent_signed_in` in `core/editor/agent.rs`; `start_agent_shell`, `shell_done`, and `ShellPurpose::AgentAuth` in `core/editor/shell.rs`; `auth_methods` and `need_auth` in `acp/` | An agent's ordinary methods go through `authenticate`; its terminal methods (ACP's terminal authentication) run with the terminal handed over, in the agent's environment, and the service then opens the session again |
| Sessions and the pane | `AgentState` (`sessions`, `shown`), `agent_show`, `agent_target`, `agent_header` | Sessions of any agents run at once; the pane of a tab page shows one of them; `:Agent sessions` and `:Agent show {n}` switch. The header is the transcript buffer's listing name |
| Questions | `Question` and `agent_prompt_for` | One queue for every session; each question names its agent and session (`Agent claude (session 1) wants to read …`) |
| Agent writes and turns | `EditState` (`agent_changed`, `waiting`, `saves`, `saving`, `mirrors`), `TurnRecord`, `FileRecord` in `core/editor/agent_edit.rs` | Writes go into buffers and are saved one at a time; each turn keeps the files' content from before it for review and reject; the local buffer of a file in a container's bind mount follows the save |
| The picker | `PickerSource::AgentSessions` and `open_items_picker` | A picker of items that are not files; a picker of agents is another source |
| Named actions and keys | `NamedAction::AgentNew` and `AgentToggle` in `core/keymap/mapping.rs`; `<Leader>an` and `<Leader>aa` in `core/editor/mappings.rs` | `agent.new` runs `:Agent new` without a name |
| Completion | `SUBCOMMANDS` in `core/editor/agent.rs`, used by `core/editor/cmdcomplete.rs` | `:Agent` subcommands, agent names after `new`, and session numbers after `show` |
| Configuration and trust | `config/mod.rs`; `RESTRICTED_SECTIONS` in `config/project.rs`, which refuses `[agents]` in a project's configuration | A `[gateways]` table, refused in a project's configuration too |
| Tests | `FakeAgent` in `src/testing/`; `core/editor/agent_tests.rs`; `acp/tests.rs`; the fake `ssh` and container engine scripts of `env::ssh` and `env::container`; `[agents.fake]` in `tests/pty.rs`; `fuzz_configuration` in `tests/fuzz.rs`; `every_configuration_key_has_a_help_tag` in `config/mod.rs` | Fake agents stand for every provider; no test needs an account |

### 3.2 Problems found while planning

1. **A default hides in three places.** `agent_new` falls back to the agent of the session shown,
   then to `DEFAULT_AGENT` (`claude`). `:Agent toggle` without a session and `agent.new`
   (`<Leader>an`) both call it without a name. A user who has installed only Codex gets a failed
   Claude session, and with six presets the choice guru makes is arbitrary.
2. **The pane has one shown session for all tab pages.** `AgentState::shown` is global, so a tab
   page cannot keep Claude in its pane while another keeps Codex, and `:Agent` commands act on
   whichever session was shown last, in any tab page.
3. **A session out of sight ends its turn silently.** Unless the turn wrote files and its
   agent's `review` is `"always"`, nothing tells the user that a session in another tab page, or
   one not shown, has answered.
4. **An agent's unsaved change is any agent's.** `EditState::agent_changed` is one set of
   buffers for all sessions. `agent_write` asks before writing over unsaved changes only when
   they are not in it, and `agent_changed_mirror` applies the same rule to the local buffer of a
   file in a container's bind mount. So a write of session B over a change of session A that is
   not yet saved, or whose save failed, replaces it without a question.
5. **Turns are named only by number.** Review tab pages are named `[before turn N] {file}`, and
   each session counts its turns from 1, so two sessions' review tab pages can have the same
   name. A reject that finds a file changed after its turn wrote it asks without saying that
   another agent changed it.
6. **A preset's environment cannot be kept.** `AgentsConfig::new` replaces a preset's
   `environment` with the table's, so a preset cannot set a variable (such as Codex's
   `NO_BROWSER`, or the variables that point an agent at OpenRouter) that survives a user's
   `environment = { OPENAI_API_KEY = "…" }`.
7. **Signing in depends on what the agent offers.** guru offers only the methods an agent
   advertises, and an agent that needs a sign-in but offers none fails to start ("the agent
   needs a sign-in but offers no way to sign in"). Copilot CLI's ACP server documents none
   ([§4.2](#42-github-copilot-cli)), and Codex's ChatGPT method opens a browser where the agent
   runs, which in a container or on an SSH host there is not ([§4.1](#41-openai-codex)). The
   methods are not kept after the question, so the user cannot sign in again later.
8. **An agent cannot start from a preset under another name.** `[agents.claude-or]` starts from
   the defaults, not from the `claude` preset, so the same program with other settings, such as
   Claude through OpenRouter beside Claude through Anthropic, must repeat the preset by hand.
9. **Agents in one container share one user.** Every agent in a devcontainer runs as the same
   user, so each can read the credentials the others keep in their home directories, and the
   environment of their processes. This is new only in that several providers' credentials now
   sit together ([§7](#7-security)).
10. **On an SSH host, variables are on a command line.** `SshEnv::spawn_process` runs the
    wrapper with `posix::wrapped`, which passes each variable as an argument (`NAME=value`) of
    the remote `sh`. The values of `[agents.<name>] environment` and of
    `[language_servers.<name>] environment` are then in the process list of the host, which its
    other users can read, at least until the wrapper starts the program, and in any record of
    commands the host keeps. Review M8 H-5 took them off the command line in containers
    (`wrapped_inheriting`), and the help said so only of containers. A gateway key would have
    gone the same way. P3 fixed it ([§6.6](#66-variables-on-ssh-hosts)).
11. **A sign-in that fails goes on as if it had worked.** `shell_done` hands every finished
    sign-in to `agent_signed_in`, whatever its exit status, so a sign-in the user cancelled, or
    whose program is missing, opens the session again, which asks for a sign-in again.
12. **An agent's change stays the agent's after the user edits it.** A buffer whose agent save
    failed stays in `agent_changed` until a save or a reject, also after the user edits it, so a
    later write of the agent replaces the user's edits without a question. The local buffers of
    bind mounts already compare their text for this; the agent's own buffers do not.

---

## 4. The Providers

What each provider documents, as checked on 2027-01-01 ([Appendix A](#appendix-a-sources)).
What the documents do not settle is marked *to check in P1*.

### 4.1 OpenAI Codex

- **Program.** `codex-acp`, an ACP server on standard input and output, from the npm package
  `@agentclientprotocol/codex-acp` (Apache-2.0). The adapter moved from `zed-industries/codex-acp`,
  archived on 2026-07-22, to `agentclientprotocol/codex-acp`; the old package
  (`@zed-industries/codex-acp`) is not for new installs.
- **Install.** `npm install -g @agentclientprotocol/codex-acp`, which brings a matching
  `@openai/codex`; `CODEX_PATH` names another Codex binary. The Node.js version it needs is not
  stated (*to check in P1*).
- **Signing in.** The adapter offers ChatGPT sign-in, which needs a browser where the agent
  runs and which `NO_BROWSER=1` hides, and API keys in `CODEX_API_KEY` or `OPENAI_API_KEY` (the
  first wins). Codex's own `codex login --device-auth` signs in with a code typed into any
  browser; OpenAI marks it beta, and it must be allowed in the ChatGPT account's security
  settings or by a workspace administrator. Codex keeps the credentials in `~/.codex/auth.json`.
  Whether the adapter uses credentials stored by `codex login`, whether `codex` is on the `PATH`
  after installing the adapter alone, whether `NO_BROWSER=""` turns the hiding off, and the
  mode of `auth.json` are *to check in P1*.
- **ACP.** `session/load`; modes and session options for the model, reasoning effort, approval,
  and sandbox; tool calls with permission requests; slash commands (`/review`, `/compact`,
  `/status`, …). The README names ACP v1 and v2 without a version number; that it accepts guru's
  v1 is *to check in P1*.
- **Variables that matter to guru.** `INITIAL_AGENT_MODE` (the preset leaves it unset, D5),
  `NO_BROWSER`, `CODEX_API_KEY`, `OPENAI_API_KEY`, `MODEL_PROVIDER`, `CODEX_CONFIG`.

### 4.2 GitHub Copilot CLI

- **Program.** `copilot --acp --stdio`: Copilot CLI's own ACP server (standard input and output
  are the default transport). GitHub announced it as a public preview on 2026-01-28, and its
  reference page still says "public preview and subject to change".
- **Install.** `npm install -g @github/copilot` with Node.js 22 or newer, or the install script
  (`curl -fsSL https://gh.io/copilot-install | bash`), Homebrew, or a release binary. On Linux it
  needs OpenSSL's libraries.
- **Signing in.** `copilot login` signs in, with a device code by default in containers and over
  SSH (`--device-code` asks for it). A token can come instead from `COPILOT_GITHUB_TOKEN`,
  `GH_TOKEN`, or `GITHUB_TOKEN`, in that order: a fine-grained personal access token with the
  "Copilot Requests" permission (classic tokens are not accepted). Without a keyring, as in most
  containers, Copilot CLI keeps its token in plain text in `~/.copilot/config.json`; the file's
  mode is *to check in P1*. The ACP page documents no `authenticate` method; what an ACP session
  without credentials does is *to check in P1*. Interactive commands such as `/login` do not work
  over ACP.
- **Plans and policy.** It needs a Copilot subscription, unless a model provider of the user's
  own is configured (BYOK: `COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_API_KEY`, and the
  model in `COPILOT_MODEL`). An organization can turn Copilot CLI off. Each prompt uses a
  premium request.
- **ACP.** Sessions with a working directory, prompts with text, images, and resources,
  streamed updates, permission requests for tools, cancel; slash commands are advertised with
  `available_commands_update`. Server flags such as `--available-tools` and `--excluded-tools`
  apply to every session; the preset passes none that allow tools without asking (D5).

### 4.3 Moonshot AI Kimi Code CLI

- **Program.** `kimi acp`, from Kimi Code CLI, the npm package `@moonshot-ai/kimi-code` (MIT),
  whose program is `kimi`. The older Python Kimi CLI (`kimi-cli`) is archived, and its README
  says existing installations will stop working; it also installs `kimi`, so the two conflict.
  The PyPI package `kimi-code` is a legacy alias of `kimi-cli`, not the new CLI.
- **Install.** `npm install -g @moonshot-ai/kimi-code` with Node.js 24.15 or newer, or the
  install script (`curl -fsSL https://code.kimi.com/kimi-code/install.sh | bash`), which needs
  Linux with glibc 2.28 or newer on x86-64 or aarch64: musl systems such as Alpine are not
  supported.
- **Signing in.** `/login` in `kimi`'s terminal interface: Kimi Code's sign-in with a device code,
  or a Kimi platform API key. Its ACP server advertises a terminal sign-in method and answers
  `authenticate` with `authRequired` until the user has signed in. Keys are not read from the
  environment (`export KIMI_API_KEY=…` does nothing); they go in its `config.toml`, or a
  provider's `api_key_env` names a variable. The modes of the files under `~/.kimi-code` are *to
  check in P1*.
- **ACP.** `session/load` and resume; modes (Plan, `auto`, and `yolo`, which skips its
  permission requests); the client's file access and terminals when the client offers them, as
  guru does; slash commands. Its documents name "ACP 0.23"; that it accepts guru's v1 is *to
  check in P1*.

### 4.4 OpenRouter

- **What it is.** A gateway that serves many providers' models behind one account and key
  (`sk-or-v1-…`), with an OpenAI-compatible API at `https://openrouter.ai/api/v1` (Chat
  Completions and Responses) and an Anthropic-compatible one at `https://openrouter.ai/api`. It
  is not an agent, and none of its documents mentions ACP.
- **Claude.** OpenRouter documents Claude Code with environment variables alone:
  `ANTHROPIC_BASE_URL=https://openrouter.ai/api` (not `/api/v1`, because Claude Code adds
  `/v1/messages`), `ANTHROPIC_AUTH_TOKEN` set to the key, `ANTHROPIC_API_KEY` set explicitly
  empty, and the models in `ANTHROPIC_DEFAULT_OPUS_MODEL`, `ANTHROPIC_DEFAULT_SONNET_MODEL`, and
  `ANTHROPIC_DEFAULT_HAIKU_MODEL` (such as `~anthropic/claude-sonnet-latest`). It warns that this
  is "only guaranteed to work with the Anthropic first-party provider". The Claude Agent SDK,
  which `claude-agent-acp` is built on, takes the same variables; that the adapter passes them
  through, and that an empty `ANTHROPIC_API_KEY` reaches it as set and empty, not unset, are *to
  check in P1*.
- **Codex.** OpenRouter documents Codex through `~/.codex/config.toml`
  (`model_provider = "openrouter"`, `[model_providers.openrouter]` with
  `base_url = "https://openrouter.ai/api/v1"` and the key from an `auth` command or `env_key`),
  not through environment variables alone. Whether `codex-acp`'s `MODEL_PROVIDER` and
  `CODEX_CONFIG` can do the same is *to check in P1*.
- **Copilot.** GitHub's BYOK variables take an OpenAI-compatible base URL and key; that Copilot
  CLI works with OpenRouter through them is *to check in P1*.
- **Kimi.** Kimi Code CLI takes other providers in its `config.toml`; that
  `KIMI_MODEL_NAME` and `KIMI_MODEL_API_KEY`, its variables for a model of one run, can reach
  OpenRouter is *to check in P1*.
- **Data.** OpenRouter says it does not log prompts unless the user opts in, and routes each
  request to one of the model's providers. Whether providers that keep data may serve the
  account's requests (zero data retention, `data_collection`) is set in OpenRouter's privacy
  settings; an agent sends no such setting.

### 4.5 Terms for third-party clients (P0)

Checked on 2027-01-01 from each provider's own pages ([Appendix A](#appendix-a-sources)), for the
maintainer's review (D19). No provider's text forbids starting its agent's program from an ACP
client with the user's own account. Two points need the maintainer's judgement before the
presets are released: OpenAI's ChatGPT sign-in, and GitHub's pre-release terms.

- **OpenAI (`codex`).** The Terms of Use (effective 2026-01-01) do not mention third-party
  clients. They forbid sharing account credentials and using software to "automatically or
  programmatically extract data or Output". The help page on Codex with a ChatGPT plan covers
  OpenAI's own clients, and says that in other IDEs "you can also run the Codex CLI in the IDE's
  terminal". Codex's authentication page recommends API keys for programmatic use and marks the
  device-code sign-in as beta. No page says that a ChatGPT sign-in may be used through
  `codex-acp` under another client, and none forbids it. The preset runs Codex's own program,
  signed in with Codex's own `codex login`, for the user and with the user's account; guru reads
  no token.
  - *For the maintainer:* keep `codex login --device-auth` as the preset's `sign_in`, or point
    ChatGPT users to an API key (`OPENAI_API_KEY`) as the way OpenAI documents for programs.
- **GitHub (`copilot`).** The page on Copilot CLI's ACP server says the server is for building
  Copilot support "into any editor or development environment", with standard input and output
  "the recommended setup for IDE integration". It marks the server as "public preview and
  subject to change". The Pre-release License Terms cover public previews in general but do not
  name Copilot CLI. If they apply, they bar use "in any active production environment" and
  combining the software with an application for others to use. guru ships no part of Copilot
  CLI; it starts the user's own installation.
  - *For the maintainer:* decide whether the pre-release terms apply to the ACP server. The help
    marks the server as a preview.
- **Moonshot AI (`kimi`).**
  - Kimi Code's README and its guide to IDEs describe ACP clients starting `kimi acp` and reusing
    the CLI's sign-in. The clients they name are Zed, JetBrains, and others.
  - Its documentation, read in Chinese, says three things: members may use their benefits in
    third-party platforms; requests from third-party tools count toward the same quota; and
    changing the client's identifier (its User-Agent) is a violation. guru runs `kimi` itself and
    sets no identifier.
  - The user agreement could not be read: its page served only a headline.
  - *To check again* before the preset is released.
- **OpenRouter (`openrouter`).**
  - The Terms of Service (last updated 2026-08-31) expect tools that "interoperate, integrate, or
    connect with the Service". They forbid reselling API access, scraping, and using third-party
    tools to reach restricted models, and each model's own terms apply.
  - Its guide to Claude Code documents the variables the preset sets, billed to the account's
    credits. It warns that this is "only guaranteed to work with the Anthropic first-party
    provider".
  - The preset uses an OpenRouter key, not an Anthropic subscription. Anthropic's terms for
    Claude Code and the model terms that OpenRouter passes on were not part of this check.

---

## 5. User Experience

### 5.1 Starting an agent

- `:Agent new {name}` starts a session of the agent `{name}`, as today. Without a name it starts
  nothing and says which agents there are:

  ```
  guru: :Agent new needs an agent: antigravity, claude, codex, copilot, kimi, openrouter
  ```

  The session shown no longer decides the agent, and no setting names a default (D1).
- `:Agent agents` opens a picker of the agents: each line gives the name, the command line, and
  the gateway if there is one. An agent whose gateway has no key says so, before it is chosen:

  ```
  openrouter  claude-agent-acp via OpenRouter (needs api_key)
  ```

  Choosing one starts it, as `:Agent new {name}` does (D2).
- `<Leader>an` (the named action `agent.new`) opens the same picker, and so do `:Agent toggle`,
  `:Agent`, and `<Leader>aa` when there is no session.
- In a local working directory, all of them show the error of today before anything opens,
  so that the picker is never a step towards a refusal.
- `<Tab>` completes agent names after `:Agent new`, and session numbers and the names of the
  agents that have sessions after `:Agent show`.
- `:Agent restart` starts the session's own agent again, as today.

### 5.2 The agents

| Name | Runs | Install it where the agent runs | Sign in |
|---|---|---|---|
| `antigravity` | `agy acp` | The Antigravity CLI | With `agy`, once |
| `claude` | `claude-agent-acp` | `npm install -g @agentclientprotocol/claude-agent-acp` (Node.js 22 or newer) | As the adapter's documentation says |
| `codex` | `codex-acp`, with `NO_BROWSER=1` | `npm install -g @agentclientprotocol/codex-acp`, and `@openai/codex` for `codex login` | `:Agent login` (`codex login --device-auth`), or `OPENAI_API_KEY` in its `environment` |
| `copilot` | `copilot --acp --stdio` | `npm install -g @github/copilot` (Node.js 22 or newer), or GitHub's install script | `:Agent login` (`copilot login --device-code`), or `COPILOT_GITHUB_TOKEN` in its `environment` |
| `kimi` | `kimi acp` | `npm install -g @moonshot-ai/kimi-code` (Node.js 24.15 or newer), or Moonshot AI's install script; not the Python `kimi-cli` | The sign-in it offers, in the terminal (`/login`) |
| `openrouter` | `claude-agent-acp`, pointed at OpenRouter | As `claude` | `api_key` in `[gateways.openrouter]` |

The commands and sign-in programs are those P1 confirms; the help marks Copilot's ACP server as
a preview of GitHub's. Presets never download the agent when it starts (D3), and never turn off
its questions (D5).

### 5.3 Signing in

- When an agent says that the user must sign in, guru asks, as today, with the agent's own
  methods numbered after `[L]ater`, and after them the agent's `sign_in` command, if it has one:

  ```
  Agent copilot (session 2) needs you to sign in. How?
  1: copilot login --device-code (in the terminal)
  [L]ater, (1):
  ```

  An agent that offers no method and has no `sign_in` still fails to start, with the message of
  today and a pointer to `sign_in`.
- `:Agent login` signs in to the session's agent at any time: it runs the agent's terminal
  method, if the agent offered one, or else its `sign_in` command, in the terminal, in the
  agent's environment and project root, as terminal methods run today. It works on a session
  that is ready, waiting for a sign-in (it answers the waiting question), failed, or ended, so
  that an agent that could not start for want of credentials can be signed in and started. It
  is refused while the session is starting, while a turn runs (`guru: the agent is working;
  :Agent cancel stops it`), and while a shell command runs (`guru: a shell command is already
  running`). An agent with neither gets `guru: agent {name} has no sign-in program: set sign_in
  in [agents.{name}]`.
- When the program succeeds (exit status 0), the agent starts again, so that it reads the new
  credentials (D7). A terminal method chosen in the sign-in question opens the session again,
  as today, without restarting the agent.
- When the program fails, is interrupted, or cannot be found, nothing starts again: the
  transcript says `the sign-in did not finish (exit status 1); :Agent login tries again`, and
  the session keeps its state (D22).
- `[agents.<name>] sign_in = ["program", "arg", …]` sets or replaces the command, and
  `sign_in = []` removes a preset's (D26).
- Codex's ChatGPT method, which would wait for a browser in the container, is hidden by the
  preset's `NO_BROWSER=1`; `codex login --device-auth` signs in to ChatGPT with a code instead
  (D8).
- On an SSH host, a sign-in program runs without the agent's `environment`, as terminal methods
  do today, because `ssh -t` could pass it only on its command line.

### 5.4 OpenRouter

OpenRouter is a source of models that agents can use (D11). Its key goes in one place, and each
agent that should use it says so:

```toml
[gateways.openrouter]
api_key = "sk-or-v1-…"

# The preset: the Claude adapter through OpenRouter. The model is optional.
[agents.openrouter]
model = "~anthropic/claude-sonnet-latest"

# Another agent through OpenRouter, under its own name (if P1 confirms Copilot's variables).
[agents.copilot-or]
preset = "copilot"
gateway = "openrouter"
model = "~anthropic/claude-sonnet-latest"
```

- `gateway = "openrouter"` gives the agent the environment variables that point its program at
  OpenRouter, with the key from `[gateways.openrouter]` and the agent's `model`. For the Claude
  adapter they are `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, an empty `ANTHROPIC_API_KEY`,
  and, with `model`, the three `ANTHROPIC_DEFAULT_*_MODEL` variables; for the others, the
  variables P1 confirms ([§4.4](#44-openrouter)). A variable set to the empty string reaches the
  agent set and empty, not unset.
- `preset = "{name}"` starts an agent from a preset under a name of its own (D13), so that
  `claude` and `openrouter`, or `copilot` and `copilot-or`, are different agents that run side by
  side.
- `model` takes a model's name (non-empty, without control characters), and only on an agent
  that has a gateway: its own `gateway`, or its preset's, as `[agents.openrouter]` above has.
- Only an agent whose program guru knows how to point at a gateway takes `gateway`: in the first
  version, the Claude adapter and whichever of Copilot, Codex, and Kimi P1 confirms. Elsewhere it
  is a configuration error that names the agent (D14); the help shows how to set Codex and Kimi
  up for OpenRouter in their own configuration files where the agent runs.
- Starting an agent whose gateway has no key starts nothing:
  `guru: agent openrouter needs api_key in [gateways.openrouter]`.
- The key reaches the agent as its other environment values do: in a container through the
  engine's environment, on an SSH host on the wrapper's standard input (D21), never on a command
  line, and it is never shown, not even in a configuration error about it.
- The help says what OpenRouter does with the code an agent sends ([§4.4](#44-openrouter)), that
  its privacy settings decide which providers may serve the account, and that the Claude adapter
  is made for Anthropic's models.

### 5.5 Several agents in one project

Sessions of different agents can already run at once; these changes make that work well (R5).

- **Starting.** `:Agent new claude` and `:Agent new codex` in one tab page start two sessions;
  the pane shows the one started last.
- **Switching.** `:Agent show {n}` shows session `{n}`, and `:Agent show {name}` the latest
  session of that agent, so `:Agent show codex` is enough with one Codex session. A number that
  names a session is read as one first, also when an agent has that number as its name (agent
  names may be all digits); otherwise the word is an agent's name, and with no session of it,
  `guru: no session of agent {name}` (D25). `:Agent sessions` lists every session with its
  agent, its state, its project, and how many of its turns wait for review.
- **Tab pages.** Each tab page's pane shows its own session (D15). Two tab pages on one project
  (`:tabnew` and `:tcd`) can show Claude in one and Codex in the other, and `:Agent` commands
  act on the session of the current tab page's pane. A new tab page shows the session whose
  transcript or prompt its window holds, if any, so `CTRL-W T` in the pane keeps showing that
  session; otherwise it shows none until asked, and `:Agent toggle` there opens the
  session shown last anywhere.
- **The header.** After the session's own state, the header names the other sessions that wait
  for an answer: `claude #1: ready · codex #2 waiting for you`. Every session's header is made
  again whenever a question is asked or answered, so no tab page shows a stale one.
- **Out of sight.** When a turn ends in a session that the current tab page does not show, a
  message says so: `codex #2 finished turn 3: :Agent show 2`. Questions already name their agent
  and session, and are asked wherever the user is.
- **Overlapping turns.** When a turn starts while another session's turn runs in the same
  project (the same environment, and one root within the other), both transcripts get a note:
  `> guru: codex #2 is also working in this project`. Nothing is locked (D16): the agents may
  change the same files, and the rules below keep their changes apart.
- **One file, two agents** (D17, D24):
  - An agent's change that is not saved yet belongs to its session, and only while the buffer
    holds what that session's write left there: once the user edits the buffer, or undoes, the
    changes are the user's.
  - A write of one session to a file whose save for another session is running or waiting
    waits for that save to end; then it goes on as any write does. So it asks only if the other
    session's change is still unsaved, because its save failed.
  - A write over unsaved changes that are not the writing session's own asks, as a write over
    the user's changes does today, and says whose they are: `Agent codex (session 2) wrote
    src/args.rs, which has unsaved changes of claude #1's.` The same holds for the local buffer
    of a file in a container's bind mount.
  - When a write changes a file that an open turn of another session also changed, both
    transcripts get a note, and rejecting the earlier turn asks before it restores, naming the
    later session:

    ```
    src/args.rs changed after the agent wrote it in turn 3; codex #2 wrote it since.
    Restore the version from before the turn anyway? [K]eep it, (R)estore:
    ```

- **Review tab pages** are named after the session and the turn:
  `[before codex #2 turn 3] src/args.rs`. Each turn and file has one; reviewing it again goes to
  the open one.
- **Credentials.** The help says that agents in one container run as one user and can read
  each other's credentials, and suggests keys limited to what each agent needs
  ([§7](#7-security)).

### 5.6 Installing agents in a devcontainer

guru installs nothing (R8), so the help shows how a project's devcontainer can carry several
agents, in a `devcontainer.json`:

```jsonc
{
  "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
  "features": { "ghcr.io/devcontainers/features/node:1": { "version": "24" } },
  "postCreateCommand": "npm install -g @agentclientprotocol/claude-agent-acp @agentclientprotocol/codex-acp @openai/codex @github/copilot @moonshot-ai/kimi-code"
}
```

Node.js 24 satisfies every agent's requirement, Kimi's being the highest. An Alpine image cannot
run Kimi's install script's binary. Each agent is signed in once in the container, whose home
directory keeps the credentials until the container is made again.

---

## 6. Design

### 6.1 Configuration

- `AgentConfig` gains:
  - `sign_in: Option<Vec<String>>`, the program and arguments `:Agent login` runs;
  - `gateway: Option<GatewayUse>`: the gateway, the model, and whether the gateway has a key
    (`key_set`), for the picker, `agent_new`, and notes. It holds no key;
  - `gateway_style: Option<GatewayStyle>`, how the program takes a gateway (`Anthropic` for the
    Claude adapter; the styles P1 confirms for the others). Only presets set it.
- `AgentOverride` gains `preset`, `sign_in`, `gateway`, and `model`; `config/agents.rs` adds them
  to `AGENT_FIELDS`, and rejects unknown keys as it does today. It checks:
  - `preset` and `gateway`: plain names;
  - `sign_in`: a list of strings without NUL whose first string, the program, is not empty;
    the empty list removes a preset's command (D26);
  - `model`: a non-empty string without control characters or spaces around it.
- `AgentsConfig::new(overrides, gateways)` builds each agent in this order:
  1. the preset named by `preset`, or the preset of the agent's name, or the defaults;
  2. the table's fields, as today;
  3. the environment, key by key: the preset's, then the gateway's variables, then the table's,
     a later value replacing an earlier one (D6). A value may be the empty string, and stays one.
- `preset` names a preset, not another configured agent, so there are no chains or loops; an
  unknown preset is a configuration error.
- A table's `command` whose file name (the part after the last `/`) differs from the preset
  program's is another program: the agent loses the preset's install hint, as today, and its
  `sign_in` (unless the table sets one) and gateway style. A command with the same file name,
  such as the preset's program under a full path, keeps all three (D23).
- Whether `gateway` and `model` are allowed is decided on the agent as built, so that `model`
  on `[agents.openrouter]` uses the preset's gateway. `config/mod.rs`, which builds the agents
  and knows where each key is, reports these errors with the file, line, and key path:
  an unknown gateway, `gateway` on an agent without a style, and `model` on an agent without a
  gateway.
- A new `core::agent::gateway` module holds `Gateway` (only `OpenRouter`, with its two base
  URLs), `GatewayStyle`, `GatewayUse`, and `GatewaysConfig`, the keys from `[gateways.<name>]`,
  whose `Debug` shows no key, as `AgentConfig`'s shows no environment values. `variables(style,
  key, model)` gives the variables for a style.
- `config/gateways.rs` reads `[gateways.openrouter]` with `deny_unknown_fields`: `api_key`, a
  non-empty string without spaces or control characters. Its errors are reported on the key's
  line and name the key path and the rule, never the value (`gateways.openrouter.api_key: must
  be a non-empty string without spaces or control characters`).
- `config/project.rs` adds `gateways` to `RESTRICTED_SECTIONS` ("a gateway's key is the user's
  credential"), so a project's configuration cannot set it, and an approved project
  configuration keeps the user's `[gateways]`, as it keeps the user's `[agents]`.
- `every_configuration_key_has_a_help_tag` gets `gateways.x`, and the help tags each new key.
- A missing key is not a configuration error, because the key may be added later: the agent's
  `key_set` is false, and starting it is refused ([§5.4](#54-openrouter)). `:Config reload`
  applies to sessions started after it, as today, `key_set` included.

### 6.2 Starting without a default

- `DEFAULT_AGENT` goes. `agent_new` takes a name; `ex_agent` refuses `:Agent new` without one
  with the list of agents, in the order `AgentsConfig::names` gives: the presets, which stay
  alphabetical, then the agents the configuration adds.
- `:Agent agents` and `agent.new` call `agent_pick`, which checks the working directory as
  `agent_new` does, then opens `PickerSource::Agents` with a `PickTarget::Agent` for each agent;
  `:Agent toggle` without a session does the same. A pick calls `agent_new`. An item says
  `(needs api_key)` when its agent's `key_set` is false.
- `agent_new` refuses an agent whose gateway has no key, before a session is made.
- `SUBCOMMANDS` gets `agents`, with the help tag `{#:Agent-agents}`.
- Picker items, notes, and messages that hold an agent's name, a command line, or a path pass
  through `make_visible`, as the pane's other text does (the `agent_pane_hostile_text`
  snapshot).

### 6.3 Signing in

- The ACP service's `need_auth` fails the start only when the agent offers no method and its
  configuration has no `sign_in`; otherwise it sends `AgentEvent::AuthRequired`, whose list of
  methods may then be empty.
- `Question::SignIn` keeps the agent's methods and adds the configured `sign_in` command as a
  last method. Choosing it runs the command through `start_agent_shell` with the terminal handed
  over, in the session's environment and project root, as a terminal method runs; only the
  command line differs.
- `ShellPurpose::AgentAuth` gets what to do afterwards: `AfterSignIn::Open(method)` for a
  terminal method chosen in the question, which asks the service to open the session again, as
  `agent_signed_in` does today, or `AfterSignIn::Restart` for a `sign_in` command and for
  `:Agent login`, which restarts the agent (`agent_restart`). An agent that can load its session
  continues the conversation, as after `:Agent restart`.
- `use_shell_outcome` does either only when the program exited with status 0. Otherwise, as
  when the program could not start or was interrupted, the transcript says the sign-in did not
  finish, with the exit status or signal, and the session keeps its state: nothing is sent and
  nothing restarts (D22). This applies to terminal methods too.
- `AgentInfo` gains `auth_methods`, the methods of the agent's `initialize`, which the service
  already holds, so that the session keeps them after it starts. `:Agent login` uses the first
  terminal method among them, if the agent advertised one, or else `sign_in`.
- `:Agent login` is refused while the session is `Starting`, while a turn runs, and while a
  shell command runs (`start_agent_shell` already refuses the last). On a `SigningIn` session it
  removes the waiting `Question::SignIn`. On a `Failed` or `Ended` session it chooses the same
  way, from the methods of the agent's last start, and then restarts the agent. A session whose
  process never started has no `auth_methods`, so it signs in only through `sign_in`.
- `SUBCOMMANDS` gets `login`, with the help tag `{#:Agent-login}`.

### 6.4 Sessions and tab pages

- `TabPage` gains `agent_shown: Option<SessionId>`; `AgentState::shown` stays as the session shown
  last anywhere, for `:Agent toggle` in a tab page that has shown none. A new tab page's
  `agent_shown` is the session whose transcript or prompt its window holds, or none.
- `agent_target` becomes: the session whose transcript or prompt is the current buffer, else the
  current tab page's shown session, else none. A session that ends stays shown, as today.
- `:Agent show {arg}` reads `{arg}` as a session number first, if a session has that number;
  else as an agent's name, picking that agent's session with the highest number; else it is an
  error (D25).
- `agent_header` adds the other sessions that have a question waiting, in the order of the
  queue, as many as the status line's width allows. A new `agent_headers` makes every session's
  header again, and runs whenever the queue or the question asked changes.
- `agent_turn_ended` gives its message when no window of the current tab page shows the
  session's transcript.
- `agent_send_now` looks for other sessions with a turn running whose environment is the
  session's and whose root is within its root, or holds it, and notes both transcripts.
- Completion after `:Agent show` offers the session numbers and the names of the agents that
  have sessions.

### 6.5 Writes of several sessions

- `EditState::agent_changed` becomes a map from buffer to `AgentChange { session, revision }`:
  the session whose write put the buffer's unsaved text there, and the buffer's `Revision` after
  it. A buffer's changes are that session's only while the buffer is still at that revision;
  after an edit of the user's, or an undo, they are the user's (D24). `is_agents` takes the
  session it asks for.
- `agent_write` asks (`Question::Keep`) before writing over unsaved changes that are not the
  writing session's own. The question names the user or the session they belong to, and keeping
  them refuses the write, as keeping the user's does today.
- A write to a buffer with a save of another session's running or queued waits, in `waiting`,
  until no such save is left, and then goes on as any write. A session's own later write does
  not wait, as today.
- Mirrors, the local buffers of files in a container's bind mount, record the session whose save
  put text in them. `agent_changed_mirror` takes the writing session, and a mirror that holds
  another session's unsaved text is a conflict, named in `Question::Keep`, as the user's
  changes are. `agent_follow_mirror` records the writing session as the mirror's owner.
- `FileRecord` gains the sessions and turns that wrote the file after it. `agent_record` adds the
  writing turn to the records of other sessions' open turns for the file, and notes both
  transcripts. `Question::RestoreChanged` names the later session when there is one.
- Review tab pages are named `[before {agent} #{session} turn {turn}] {file}`, through
  `make_visible`, and there is one buffer for each session, turn, and file, which reviewing again
  reuses.
- Nothing else changes: each turn still keeps the content from before its first write, and a
  reject still asks before it restores a file that changed after its turn wrote it, which is what
  keeps a later session's change from being lost without a question.

### 6.6 Variables on SSH hosts

This closes [§3.2](#32-problems-found-while-planning) item 10 for every process guru starts on an
SSH host, agents and language servers alike (D21). It is built (P3).

- `posix::wrapped_reading(command)` gives the wrapper's arguments and the bytes for its standard
  input. The arguments hold the number of variables and, for each, its name and the number of
  lines of its value; the input holds the values, each line ended by a line break. The wrapper
  reads each value with `read -r` before it does anything else, joins its lines with line
  breaks, so that any value without NUL arrives whole, an empty one or one with line breaks
  included, and exports it. A value with NUL, or one that is not UTF-8, is refused with an error
  that names the variable, not the value. If the input ends before the values do, the wrapper
  reports `E`, and starting fails.
- `read` is a shell builtin (it sets the shell's variables), so no value is ever an argument of a
  process. dash and bash read a pipe one byte at a time, taking no byte past the line, so the
  program reads its own input from the first byte after the values; the wrapper's tests check it
  with this machine's `sh`, and the remote tests with the test `sshd`'s. If a host's shell is
  found that reads ahead, the wrapper can read each value with `dd bs=1 count=N` instead, which
  reads one byte per call whatever the shell, and whose arguments hold only the count.
- `SshEnv::spawn_process` uses `wrapped_reading` and writes the values to the child's standard
  input as soon as it is spawned, before it reads the marker. A command whose standard input is
  `Null` gets a pipe that is closed after the values; one whose standard input is `Inherit`,
  which `spawn_process` is not given today, is refused when it has variables.
- `posix::wrapped`, which put values in the arguments, is gone. `terminal_wrapped` still does,
  for `ssh -t`, whose callers give it only what may be seen (a sign-in on an SSH host gets no
  `environment`). The container environment keeps `wrapped_inheriting`.
- The values stay out of errors and logs: errors about a value name the variable, and no error
  or log line formats a `CommandSpec`, whose derived `Debug` would show them.

### 6.7 Contracts

| Where | Contract |
|---|---|
| `AgentsConfig::new` | Ensures, as today, that every configured agent is there; and that an agent whose gateway has a key holds the gateway's variables in its environment unless its table replaced them |
| `gateway::variables` | Requires a non-empty key, which the configuration guarantees (in release builds an empty key gives no variables, and the violation is logged); ensures that every name it gives is a plain environment variable name (letters, digits, and `_`, not starting with a digit), as `config/agents.rs` requires of the user's |

`agent_new`, a private method, gets no contract: `ex_agent` gives it a word, and its body reports
a name that is no agent's. The `requires` of `gateway::variables` gets a case in
`tests/release_contracts.rs`.

### 6.8 Public items

These changes need approval (AGENTS §5.2).

| Item | Where | Why |
|---|---|---|
| `DEFAULT_AGENT` removed | `core/agent/config.rs` | There is no default (D1) |
| `AgentConfig::sign_in`, `gateway`, and `gateway_style`; `AgentOverride::preset`, `sign_in`, `gateway`, and `model` | `core/agent/config.rs` | The keys of [§6.1](#61-configuration) |
| `AgentInfo::auth_methods` | `core/agent/protocol.rs` | `:Agent login` after the session started ([§6.3](#63-signing-in)) |
| `AgentsConfig::new` taking the gateways | `core/agent/config.rs` | Gateway variables go into the environment |
| The `core::agent::gateway` module: `Gateway`, `GatewayStyle`, `GatewayUse` (with `key_set`), `GatewaysConfig`, `variables` | `core/agent/gateway.rs` | OpenRouter (D11, D14) |
| `Config::gateways` | `config/mod.rs` | `[gateways.openrouter]` |
| `PickerSource::Agents` and `PickTarget::Agent` | `core/picker.rs` | The picker of agents (D2) |
| The configuration format: `[gateways.openrouter]`, and `preset`, `sign_in`, `gateway`, and `model` in `[agents.<name>]` | `runtime/doc/agent.md` | User-visible keys |

`TabPage`, `EditState`, `FileRecord`, `Question`, `ShellPurpose`, `AgentState`, and the POSIX
wrapper are private to their modules and need no approval, but D21 changes how every process
starts on an SSH host, so it is listed with the approvals in [§11](#11-decisions). No new
dependency is needed (D20).

### 6.9 Errors

Configuration errors are `ConfigError`s, with the file, line, and key path, as today, and none
quotes a key. The pane's refusals are messages, as the pane's are today (`guru: …`, lowercase,
naming what to do). A refused variable on an SSH host is an `EnvError` of kind `InvalidInput`,
naming the variable, not its value. No new error type is needed.

---

## 7. Security

| Threat | Handling |
|---|---|
| An agent, or its sign-in, runs on the user's machine | Unchanged: every preset starts through `AgentHost` and `AgentEnvs` after the host check, and `sign_in` runs through `start_agent_shell`, the path of terminal methods, which the agent-protection plan keeps off the local machine (its E7). No key chooses where an agent runs |
| A preset downloads and runs code when it starts | Presets name installed programs, never `npx` or an install script (D3) |
| A preset skips the agent's questions | Presets pass no flag or variable that allows tools without asking (`--allow-all-tools`, `INITIAL_AGENT_MODE=agent-full-access`, Kimi's `yolo` mode) (D5). A user may add one to their own table; the help says what it gives up |
| Keys on a command line | In a container, variables reach the program through the engine's environment (review M8 H-5); on an SSH host, through the wrapper's standard input (D21, P3), so no value is an argument of any process there. Commands given the terminal on an SSH host (`ssh -t`) get no variables, as today |
| Credentials leak otherwise | Keys are in the user's configuration only: a project's configuration can set neither `[agents]` nor `[gateways]`. `Debug`, the picker, and configuration errors show no value |
| Agents in one container read each other's credentials | They run as one user, and Copilot CLI keeps its token in plain text without a keyring, Codex in `~/.codex/auth.json`, and an agent's environment is readable in `/proc` by the same user. An agent misled by what it reads could send another's token away. The help says so and recommends keys limited in scope and in credit (a fine-grained GitHub token, an OpenRouter key with a credit limit); P1 records the modes of the credential files, and the help names any that others can read. Separating agents further is [Q4](#12-open-questions-and-later-work) |
| An agent's own commands see its keys | Commands an agent runs itself, not through guru's terminals, inherit its environment, a gateway's key included, and can send it anywhere the agent can. guru's terminals get only the variables the agent asks for. The help says that an agent holds its keys, and that a key given to an agent is as safe as the agent |
| A failed sign-in loops | A sign-in that does not exit with status 0 restarts nothing and sends nothing (D22) |
| Code reaches providers the user did not expect | guru sends nothing itself. The help says that an agent sends the project's files to its provider, and that OpenRouter routes requests to a model's providers under the account's privacy settings ([§4.4](#44-openrouter)) |
| Two agents change one file | An agent's unsaved change belongs to its session until the user edits it; a write waits for another session's save of the file, and asks before replacing another's unsaved change; a reject after another session's write asks before restoring ([§6.5](#65-writes-of-several-sessions)) |
| A provider's terms forbid third-party clients | Each provider's terms are checked and recorded before its preset ships (D19) |
| Hostile output from a new agent | Unchanged: every message goes through the same size limits, queues, and sanitizing of the transcript; names and paths in pickers, notes, and tab page names go through `make_visible` |

---

## 8. Phases

Each phase is one pull request that passes the six verification commands, except P1, which
changes only this plan.

| Phase | Size | Needs |
|---|---|---|
| P0. Decisions and terms | S | — |
| P1. The agents, checked | S | P0 |
| P2. No default agent | S | P0 |
| P3. Variables off the SSH command line | M, done | P0 |
| P4. Configuration | M | P0 |
| P5. The presets and signing in | M | P1, P3, P4 |
| P6. Several agents in one project | L | P2 |
| P7. Finishing | S | P2 to P6 |

### P0. Decisions and terms (S), terms recorded 2027-01-01

*Work:* The maintainer settles D1 to D26 and approves the public items of
[§6.8](#68-public-items). The terms of OpenAI (Codex and ChatGPT sign-in), GitHub (Copilot CLI
and its preview terms), Moonshot AI (Kimi Code), and OpenRouter are checked for use through a
third-party ACP client, and the result is recorded in [§4](#4-the-providers), as the check of
Antigravity's terms is recorded in design §16.1 (D19).

*Done when:* [§11](#11-decisions) records the answers, and no provider's terms stand in the way of
its preset.

### P1. The agents, checked (S)

*Work:* In this repository's devcontainer, with today's guru and an `[agents.<name>]` table for
each agent, each agent is installed, signed in by each of its ways, and put through a session:
start, a prompt, a permission request, a file read and a write through guru, a command in a
terminal, cancel, a mode change, and restart with `session/load`. It settles what
[§4](#4-the-providers) marks *to check in P1*:

- that each accepts ACP v1 from guru, and which client capabilities it uses;
- Codex: the Node.js version; whether `codex-acp` uses the credentials `codex login
  --device-auth` stores, and whether `codex` is on the `PATH`; what `NO_BROWSER=1` leaves, and
  whether `NO_BROWSER=""` turns it off, since D6 lets a user replace a preset's variable but not
  remove it;
- Copilot: what a session without credentials does, whether a token in `COPILOT_GITHUB_TOKEN`
  is enough, and what `copilot login --device-code` does in guru's terminal;
- Kimi: its terminal method through guru's terminal sign-in, and through `:Agent login` on a
  session that is already signed in, where D7 restarts the agent instead of opening the session
  again;
- the modes of `~/.codex/auth.json`, `~/.copilot/config.json`, and the files under
  `~/.kimi-code` after signing in;
- OpenRouter: `claude-agent-acp` with the variables of [§4.4](#44-openrouter), the empty
  `ANTHROPIC_API_KEY` included, through Podman's `-e NAME` and a model of Anthropic's and of
  another provider's; Copilot's BYOK variables with OpenRouter; whether `codex-acp`
  (`MODEL_PROVIDER`, `CODEX_CONFIG`) and Kimi (`KIMI_MODEL_NAME`, `KIMI_MODEL_API_KEY`) can reach
  OpenRouter through environment variables alone.

*Done when:* [§4](#4-the-providers), [§5.2](#52-the-agents), and the gateway styles of
[§6.1](#61-configuration) state what was found, with the versions checked, and each decision
that depended on it is confirmed or changed.

### P2. No default agent (S), built 2027-01-01

*Work:* remove `DEFAULT_AGENT` and the fallback to the shown session's agent; `:Agent new`
without a name refused with the list of agents; `PickerSource::Agents`, `PickTarget::Agent`,
`agent_pick`, and `:Agent agents` in `SUBCOMMANDS` with its help tag; `agent.new`, `:Agent
toggle`, and `:Agent` without a session opening the picker; the working directory checked before
the picker opens; `runtime/doc/agent.md` and `runtime/doc/map.md`.

*Tests:* `:Agent new` without a name starts nothing, makes no buffer, and lists the agents (it
replaces `agent_new_starts_the_default_agent_in_the_working_directory`); with a session shown,
the same; `:Agent toggle` and `<Leader>an` without a session open the picker, and a pick starts
that agent; in a local working directory, each shows the error and opens nothing; an agent named
with control characters is shown visibly in the picker; completion after `:Agent new`;
`every_guru_subcommand_has_a_help_tag`; end to end in `tests/pty.rs`, `<Leader>an` and a pick
start the fake agent.

*Done when:* nothing in guru starts an agent the user did not name or pick.

### P3. Variables off the SSH command line (M), done 2027-01-01

*Work:* `posix::wrapped_reading` and `READING_WRAPPER`, which reads its variables from standard
input; `SshEnv::spawn_process` writing them, with a pipe for a command without input and the
refusal for one that inherits guru's; errors about a value that name the variable, not the
value; the conformance check `check_process_variables`; `runtime/doc/agent.md` and
`runtime/doc/lsp.md` saying how the values reach a program on an SSH host
([§6.6](#66-variables-on-ssh-hosts)); AGENTS.md, design §10.3, §16.2, and its revision
history; and finding F12 in the security review.

*Tests:* `env::posix` unit tests run the wrapper with this machine's `sh`: values that are empty,
hold `=`, spaces, quotes, `$`, a carriage return, and line breaks (a final one included) arrive
whole, and none is in the arguments; the program's input starts at the byte after the values, and
a program without variables reads all of it; input that ends before the values do is an error; a
value with NUL or not UTF-8 is refused without being shown. The wrapper's earlier tests (the
directory, missing programs, builtins, arguments as data) run through the reading wrapper.
`conformance::check_process_variables` passes for the local machine (`tests/env_conformance.rs`),
the test's `sshd`, and a Podman container (`tests/remote.rs`, where it shows that an empty value
survives `-e NAME`); the memory environment runs no programs. In `tests/remote.rs`,
`variables_given_to_an_ssh_process_are_on_no_command_line` gives the test's `sshd` a `SetEnv
PATH` whose `sh` is a shim that records its arguments, which are the wrapper's: they hold the
names but no value, the program has the values, and no process from the program up to `sshd`
shows the key. It fails with the old wrapper.

*Done when:* no process guru starts on an SSH host has a variable's value among its arguments.

### P4. Configuration (M), built 2027-01-01

*Work:* the environment merged key by key (D6); `preset`; `sign_in`, with its checks and the
empty list; the rule for a `command` of another program (D23); `core::agent::gateway`,
`config/gateways.rs`, `[gateways.openrouter]`, `gateway`, and `model`, checked on the agent as
built, with the `Anthropic` style for the Claude adapter; `key_set`; `gateways` in
`RESTRICTED_SECTIONS`; the refusal to start an agent whose gateway has no key.

*Tests:* unit tests of the merge (a preset's variable kept under a user's table, a user's value
replacing it, an empty value kept empty), of `preset` (a new name starting from a preset; an
unknown preset refused; a preset named by another agent's name refused), and of each style's
variables; configuration errors with their line and key path for an unknown gateway, `gateway`
on an agent without a style, `model` on an agent without a gateway, a bad `model`, a bad
`sign_in`, and a bad `api_key`, whose message does not hold the value; `model` on
`[agents.openrouter]` alone accepted; `sign_in = []` removing a preset's; a `command` with the
preset's file name keeping the hint, `sign_in`, and style, and another dropping them; `Debug` of
the gateways and of an agent showing no key; `[gateways]` in `.guru/config.toml` refused, and an
approved project configuration keeping the user's `[gateways]`;
`every_configuration_key_has_a_help_tag` with `gateways.x`; an agent whose gateway has no key
starting nothing, and its picker item saying so; `key_set` after `:Config reload`; the ACP
service starting two agents at once in one environment, each with its own environment, an empty
value reaching the fake agent as set; the container environment passing an empty value with `-e
NAME` (the fake engine records it); `fuzz_configuration` with the new keys in its sample;
release-contract cases.

*Done when:* an agent table can start from a preset, keep a preset's variables, and point its
program at OpenRouter, and every mistake in it is reported where it is, without a key in the
message.

### P5. The presets and signing in (M), built 2027-01-01 before P1

*Work:* the presets `codex`, `copilot`, `kimi`, and `openrouter`, with their commands, install
hints, `sign_in` commands, environment (`NO_BROWSER=1` for Codex), and gateway styles, as P1
found them; `need_auth` asking instead of failing when there is a `sign_in`;
`AgentInfo::auth_methods`; the sign-in question offering `sign_in`; `AfterSignIn` and the exit
status check (D22); `:Agent login`, with its refusals and its help tag; the help's table of
agents, signing in, OpenRouter, credential files, and the devcontainer example of
[§5.6](#56-installing-agents-in-a-devcontainer).

*Tests:* the presets' names, commands, arguments, hints, and environment; an agent that is not
installed names its install hint; a fake agent that offers a terminal method, as Kimi does, signs
in through it and the session opens again; a fake agent that offers no method and fails
`session/new` for want of credentials, as P1 finds Copilot's does, is offered its `sign_in`
command, which runs in the terminal in its environment and is followed by a restart; a sign-in
that exits with status 1, is killed by a signal, is interrupted with `CTRL-C`, or cannot be found
sends nothing and restarts nothing, and says so; `:Agent login` with a terminal method, with
`sign_in` only, and with neither; refused while starting, while a turn runs, and while a shell
command runs; on a `SigningIn` session, removing the question; on `Failed` and `Ended` sessions,
restarting after success; on an SSH host, `sign_in` gets no `environment`; the `openrouter`
preset's variables reach the fake agent and its key appears in no message, transcript, or log.

*Done when:* each new agent starts from its preset alone, once installed and signed in where it
runs, and the manual check of P1 passes again with the presets.

### P6. Several agents in one project (L), built 2027-01-01

*Work:* the shown session of each tab page, and of a new one; `agent_target`; `:Agent show
{arg}` (D25) and its completion; the header's waiting sessions, remade for every session; the
message for a turn that ends out of sight; notes of overlapping turns; `agent_changed` by session
and revision (D24), for buffers and mirrors, with the question naming whose changes they are;
writes waiting for another session's save; later writes in `FileRecord`, the notes, and the
reject question naming the later session; review tab pages named after the session, one for each
session, turn, and file; `:Agent sessions` with turns to review; the help's section on several
agents.

*Tests:*

- Tab pages: two showing two sessions, and `:Agent` commands in each acting on its own; `:Agent
  toggle` in a new tab page; `CTRL-W T` in the pane keeping its session (guru has no `:tab`
  modifier).
- `:Agent show codex` with none, one, and two Codex sessions; `:Agent show 1` with an agent
  named `1` and a session 1, and with no session 1; completion of names after `:Agent show`.
- The header with another session waiting, in a tab page that does not show it, before and after
  the question is answered.
- The message when a turn ends in another tab page, and none when it ends in view; the note when
  two turns overlap, and none when their projects differ.
- Writes: session B over session A's unsaved change (a failed save) asking and naming A, and over
  its own change asking nothing; session A's write after the user edited its failed change
  asking, and after an undo too; B's write while A's save of the file runs waiting for it, then
  going on without a question when the save succeeded and asking when it failed; B's write over
  a bind-mount mirror holding A's unsaved text asking and naming A.
- Rejects: B writing a file of A's open turn, then rejecting A's turn asking and naming B, with
  each answer.
- Review tab pages of two sessions' turns of the same number with different names, a second
  review of one reusing its buffer, and a file name with control characters shown visibly.
- End to end in `tests/pty.rs`: two fake agents in one fake container project writing one file,
  switching between them, and rejecting one's turn.

*Done when:* two agents can work in one project without one's change, or the user's, being lost
or hidden, and the user can see and reach each.

### P7. Finishing (S)

*Work:* the README; AGENTS.md ([§10](#10-documentation)); design §16.1's table of presets and
§26's risks, with the terms recorded in P0 and a line in the design's revision history; the
manual check of every preset, recorded there; a code review in `code_reviews/`; this plan moved
to `plans/completed/`.

*Done when:* the six verification commands pass and the documents describe the feature as built.
The presets are in the code before P0's terms are signed off and P1 has run: the branch is not
merged to `main`, and no release carries it, until both are done (code review M-3,
[`code_reviews/more-agents.md`](../code_reviews/more-agents.md)).

---

## 9. Test Plan

| Level | What | Where |
|---|---|---|
| Unit | Presets; the merge of environments, empty values included; `preset`; the rule for another program's `command`; gateway variables for each style; `Debug` without secrets | `src/core/agent/config.rs`, `src/core/agent/gateway.rs` |
| Configuration | The new keys and `[gateways.openrouter]`, checked on the agent as built; their errors with line and key path and without a key's value; `[gateways]` refused in a project's configuration and kept from the user's; help tags of the new keys | `src/config/` |
| Environments | The wrapper reading variables from standard input with this machine's `sh`; `check_process_variables` for the local machine; the container environment passing an empty value | `src/env/posix.rs`, `src/testing/conformance.rs`, `tests/env_conformance.rs` |
| Editor | No default ([§5.1](#51-starting-an-agent)); the picker; signing in, exit statuses, and `:Agent login` in each state; the refusal without a gateway key; tab pages, `:Agent show {arg}`, the header, messages, and notes; ownership by session and revision, writes waiting for another session's save, mirrors, their questions, and review tab pages | `src/core/editor/agent_tests.rs` |
| Service | Two agents at once in one environment, each with its own environment; an agent that needs a sign-in and offers no method, with and without `sign_in`; the restart after a sign-in command; `auth_methods` in `AgentInfo` | `src/acp/tests.rs` |
| End to end | `<Leader>an` and a pick; two fake agents in one fake container project | `tests/pty.rs` |
| Remote (ignored by default) | Variables reaching a program on the test's `sshd` with no value in any process's arguments, the wrapper's included; `check_process_variables` over SSH and in a Podman container | `tests/remote.rs` |
| Fuzz | `fuzz_configuration` with the new keys in its sample | `tests/fuzz.rs` |
| Release contracts | The `requires` of `gateway::variables` | `tests/release_contracts.rs` |
| Help | `:Agent agents` and `:Agent login` have help tags (`every_guru_subcommand_has_a_help_tag`), and so does each new preset and key (`every_configuration_key_has_a_help_tag`) | `src/core/editor/cmdcomplete.rs`, `src/config/mod.rs`, `runtime/doc/agent.md` |
| Rendering | Picker items, review tab page names, and notes with control characters in names and paths | `src/ui/snapshots/` |
| Manual | Each preset installed, signed in, and put through a session in a devcontainer and on an SSH host (P1, P7), recorded in the design | The design's §16.1 |

No test needs an account, a network, or a real agent: fake agents (`FakeAgent`, and the shell
agent of `tests/pty.rs`) stand for every provider, as they stand for Claude and Antigravity today.

---

## 10. Documentation

| Where | What | Phase |
|---|---|---|
| `runtime/doc/agent.md` | How variables reach an agent on an SSH host, in `{#config-agents.environment}` | P3 |
| `runtime/doc/lsp.md` | The same, in `{#config-language_servers.environment}` | P3 |
| `runtime/doc/agent.md` | Starting without a default and the picker (`{#:Agent-agents}`); the table of agents with a tag for each (`{#config-agents.codex}`, …); signing in and `:Agent login` (`{#:Agent-login}`), with what a failed sign-in does; the new keys (`{#config-agents.preset}`, `{#config-agents.sign_in}`, `{#config-agents.gateway}`, `{#config-agents.model}`), with `sign_in = []` and the rule for another program's `command`; OpenRouter (`{#agent-openrouter}`, `{#config-gateways}`), with what happens to the code and how Codex and Kimi can be set up in their own files; several agents in one project (`{#agent-several}`); installing agents in a devcontainer; credentials shared in one container, the modes of the credential files P1 found, and keys held by the agent's own commands | P2, P4 to P6 |
| `runtime/doc/map.md` | `<Leader>an` and `agent.new` open the picker of agents | P2 |
| `README.md` | The agents guru knows, OpenRouter, and several agents at once | P7 |
| `AGENTS.md` | §2.3 (the providers: OpenAI Codex, GitHub Copilot, Moonshot AI Kimi, and OpenRouter), §2.4 (the status), §3 (`core/agent/gateway.rs`, `config/gateways.rs`), §13 (the SSH wrapper's tests) | P7 |
| `designs/completed/initial_design_2026-12-13.md` | §16.1's presets and the terms checked, §17.2's keys, §26's risks, how variables reach SSH hosts (§10.5), and the revision history | P7 |

---

## 11. Decisions

| # | Decision | Proposal | Why |
|---|---|---|---|
| D1 | No default agent | `:Agent new` needs a name; neither the session shown nor a setting supplies one | The request. With six agents, any default is a guess, and a wrong guess starts a program the user may not have or want |
| D2 | Choosing without typing | `<Leader>an`, `:Agent agents`, and `:Agent toggle` without a session open a picker of the agents; `:Agent new` without a name is an error | Keeps the key useful without a default, and shows the agents there are; the ex command stays exact, as the request asks. The alternative, a command line filled with `:Agent new `, offers the same names with less to see |
| D3 | How presets start agents | Installed programs only; never `npx` or a script that downloads the agent | A download at each start runs code nobody pinned, and needs a network the container may not have; guru installs nothing (design §16.1) |
| D4 | The new presets | `codex` (`codex-acp`), `copilot` (`copilot --acp --stdio`), `kimi` (`kimi acp`), and `openrouter`, listed alphabetically with the others | The names users know; each provider's own ACP program ([§4](#4-the-providers)) |
| D5 | The agents' own questions | Presets start agents in the modes in which they ask, with no flag or variable that allows tools without asking | guru's permissions depend on the agent asking (design §16.3) |
| D6 | A preset's environment | Merged key by key with `[agents.<name>] environment`, the table's values winning; an empty value stays set and empty | A preset can keep a variable it needs (`NO_BROWSER`, a gateway's) while the user adds keys. For today's presets, which set none, nothing changes. A user replaces a preset's variable, with the empty string if need be, but cannot remove it; P1 checks what that means for `NO_BROWSER` |
| D7 | Signing in outside the protocol | `sign_in` and `:Agent login` run the agent's sign-in program in its terminal, in its environment; after a success guru restarts the agent. A terminal method chosen in the sign-in question opens the session again, as today | Copilot's ACP server offers no method, and Codex's ChatGPT method needs a browser where the agent runs. A restart makes any agent read new credentials, and after `:Agent login` on a running session it keeps the conversation where the agent can load it |
| D8 | Codex's sign-in | The preset sets `NO_BROWSER=1`; ChatGPT accounts sign in with `codex login --device-auth`, and API keys go in `environment` | A browser sign-in cannot finish in a container or on an SSH host, and guru forwards no port to it |
| D9 | Copilot's sign-in | `sign_in = ["copilot", "login", "--device-code"]`, or `COPILOT_GITHUB_TOKEN` in `environment`; the help marks the ACP server as GitHub's preview | What GitHub documents for containers and SSH ([§4.2](#42-github-copilot-cli)) |
| D10 | Which Kimi | Kimi Code CLI (`@moonshot-ai/kimi-code`), signed in through its own terminal method | The Python Kimi CLI is archived and will stop working ([§4.3](#43-moonshot-ai-kimi-code-cli)) |
| D11 | What OpenRouter is to guru | A gateway for agents' models, set per agent (`gateway`, `model`), with its key in `[gateways.openrouter]`; not an agent | OpenRouter serves models, not ACP; guru calls no model itself (design §16.1). One key serves every agent that uses it |
| D12 | The `openrouter` preset | The Claude adapter through OpenRouter | The one agent OpenRouter documents with environment variables alone. Its models work best from Anthropic; other models are the user's choice through `model`. The alternative is no preset, only the `gateway` key |
| D13 | Agents from presets | `preset = "{name}"` starts an agent under its own name from a preset, not from another agent | The same program with two settings, such as Claude from Anthropic and from OpenRouter, runs as two agents without copying the preset |
| D14 | Which agents take a gateway | Gateways are built in, and each preset that can use one has a style that says which variables point it there; `gateway` elsewhere is a configuration error, and so is `model` on an agent that has no gateway, its preset's counted | A gateway is useful only if guru knows the program's variables; an agent whose program needs a file of its own is set up there, as the help shows |
| D15 | The pane and tab pages | Each tab page's pane shows its own session, and `:Agent show` takes a number or an agent's name | Two agents in one project can be kept in view in two tab pages, each with its own working directory |
| D16 | Turns of two agents at once | Allowed; guru notes the overlap in both transcripts and locks nothing | The request is to use several agents in a project. A lock would serialize them, and files the agents change with their own tools are outside what guru could lock anyway |
| D17 | Writes of two sessions | An agent's unsaved change belongs to its session; another session's write over it asks, and questions, notes, and review tab pages name the session | No agent's change is lost without a question, and the user can tell which agent did what |
| D18 | Turns ending out of sight | A message names the session and how to show it | Without it, an answer in another tab page goes unnoticed |
| D19 | Terms | Each provider's terms for third-party ACP clients are checked and recorded in P0; a preset whose provider forbids it is not added | As for Antigravity (design §16.1, §26) |
| D20 | Dependencies and protocol | No new crate; guru stays an ACP v1 client | The agents are separate programs; P1 checks that each accepts v1 |
| D21 | Variables on SSH hosts | The wrapper reads them from its standard input before it starts the program, for every process guru starts on an SSH host; presets and gateways ship after it (P5 needs P3) | On the command line, the host's other users can read them. The review's other choice, refusing keys on SSH hosts, would leave `environment` and language servers' variables exposed; a file on the host would need a private place to put it and a way to remove it that survives a lost connection |
| D22 | A sign-in that fails | Only an exit status of 0 opens the session again or restarts the agent; otherwise the transcript says so, and `:Agent login` tries again | Opening the session after a cancelled sign-in only asks for a sign-in again |
| D23 | A preset's program under another command | A `command` whose file name is the preset program's keeps the preset's install hint, `sign_in`, and gateway style; any other drops them, unless the table sets `sign_in` | A full path to the same program is common, and keeps working with a gateway; another program must not get `codex login` or the Claude adapter's variables. Today any change of `command` drops the hint, so this keeps it for a full path |
| D24 | Whose change a buffer holds | An agent's unsaved change is its session's while the buffer is at the revision its write left; a write waits for another session's save of the same buffer | An edit of the user's is never taken for an agent's, and a save in progress is not mistaken for unsaved work |
| D25 | `:Agent show {arg}` | A session number first, then an agent's name (its latest session), then an error | Session numbers worked before names did, and stay exact when an agent is named with digits |
| D26 | `sign_in = []` | Removes a preset's sign-in command | A user whose agent signs in another way can turn the offer off |

**Approvals needed** (AGENTS §5.2):

- The public items of [§6.8](#68-public-items), among them removing `DEFAULT_AGENT` and the new
  configuration keys and table.
- The change of `<Leader>an` and of `:Agent toggle` without a session, from starting Claude to
  opening the picker (D2).
- The environment merge (D6), which changes what an `[agents.<name>] environment` table means
  for a preset that sets variables.
- How variables reach every process on an SSH host (D21), agents' and language servers': settled
  when the maintainer asked for the fix on 2027-01-01, and built in P3.
- The rule for a preset's program under another command (D23), which keeps the install hint for a
  full path where today it is dropped.

No Vim behavior changes, no `unsafe` code is needed, and no dependency is added.

---

## 12. Open Questions and Later Work

| # | Question | Recommendation |
|---|---|---|
| Q1 | Two sessions side by side in one tab page? | Later, if users ask: two tab pages do it now (D15) |
| Q2 | Gateways other than OpenRouter (LiteLLM, Vercel AI Gateway, a company's own), and OpenRouter's regional addresses? | Later: a `base_url` in `[gateways.<name>]` and the same styles would cover those that speak the same APIs |
| Q3 | Presets for other ACP agents, such as Goose or OpenCode, which take OpenRouter in their own configuration? | Later, each with its terms checked (D19); `[agents.<name>]` runs them today |
| Q4 | Keep agents in one container from reading each other's credentials, with a user of its own for each? | Later; it needs the container's users and the Dev Containers CLI's help. The help warns meanwhile |
| Q5 | Find agents through the ACP registry? | No: the registry's entries run through `npx` and downloads (D3) |
| Q6 | `model` for an agent without a gateway (`ANTHROPIC_MODEL`, `COPILOT_MODEL`)? | Later; `environment` sets it today |
| Q7 | A key from guru's own environment (`api_key_env`)? | No: guru passes nothing of its own environment to agents (design Q2); the key lives in the configuration or where the agent runs |
| Q8 | A limit on the number of sessions? | Not now: each is a process the user started and can stop |
| Q9 | Variables for commands given the terminal on an SSH host (`:!`, sign-in programs)? | Later: `ssh -t` gives the terminal to the command, so the wrapper cannot read them from standard input; a file on the host that the wrapper reads and removes would do, with the care D21 notes |

---

## 13. Requirements Traceability

| Requirement | Where it is met |
|---|---|
| R1 | [§5.1](#51-starting-an-agent), [§6.2](#62-starting-without-a-default); D1, D2; P2 |
| R2 | [§4.1](#41-openai-codex), [§5.2](#52-the-agents), [§5.3](#53-signing-in); D4, D7, D8, D22; P1, P5 |
| R3 | [§4.2](#42-github-copilot-cli), [§5.2](#52-the-agents), [§5.3](#53-signing-in); D4, D7, D9, D22; P1, P5 |
| R4 | [§4.3](#43-moonshot-ai-kimi-code-cli), [§5.2](#52-the-agents); D4, D10; P1, P5 |
| R5 | [§5.5](#55-several-agents-in-one-project), [§6.4](#64-sessions-and-tab-pages), [§6.5](#65-writes-of-several-sessions); D13, D15 to D18, D24, D25; P6 |
| R6 | [§4.4](#44-openrouter), [§5.4](#54-openrouter), [§6.1](#61-configuration); D11, D12, D14, D23; P4, P5 |
| R7 | [§7](#7-security); D3, D7 |
| R8 | [§2.3](#23-not-in-scope), [§5.6](#56-installing-agents-in-a-devcontainer); D3, D11 |
| R9 | [§6.1](#61-configuration), [§6.6](#66-variables-on-ssh-hosts), [§7](#7-security); D21; P3, P4 |
| R10 | D19; P0 |
| R11 | [§9](#9-test-plan) |
| R12 | D5; [§7](#7-security) |
| R13 | [§10](#10-documentation); P7 |

---

## 14. Risks

| Risk | Mitigation |
|---|---|
| Copilot's ACP server is a preview and may change | The preset is configuration that a release can change; P1 records the version checked; the help says it is a preview |
| A provider renames or moves its program, as Codex's adapter and Kimi's CLI did in 2026 | Presets are data, and an agent that is not installed names its install hint; `[agents.<name>]` can name another program at once |
| An agent's sign-in does not work where guru runs it | P1 tries every way before a preset ships; `:Agent login` and `sign_in` cover programs that sign in outside the protocol; keys in `environment` work without any |
| An agent does not accept ACP v1 | P1 checks; such an agent gets no preset until it does (D20) |
| Users relied on `:Agent new` starting Claude | The error lists the agents; `<Leader>an` opens the picker; the release notes say so |
| An existing `[agents.codex]`, `[agents.copilot]`, or `[agents.kimi]` table now changes a preset field by field, so fields it left out come from the preset | The release notes say so; a test pins what such a table gives |
| An SSH host's shell reads past a variable's line, which would take the program's first input | Common shells read a pipe one byte at a time; P3's tests check this machine's `sh` and the test `sshd`'s, and the conformance suite gets a check that a program started with variables reads its input intact. If a shell reads ahead, the wrapper reads values with `dd bs=1` ([§6.6](#66-variables-on-ssh-hosts)) |
| Reading variables slows starting a process on an SSH host | The lines are written right after the start, without waiting for an answer, and the marker read already waits for the wrapper; language servers and agents start once per session |
| Two agents change one file | Their unsaved changes are kept apart, a write waits for another's save, and every overwrite and restore asks ([§6.5](#65-writes-of-several-sessions)); changes made by the agents' own tools are outside guru's records, as today (design §26) |
| Agents in one container read each other's credentials | The help warns and recommends narrow keys; [Q4](#12-open-questions-and-later-work) |
| The Claude adapter misbehaves with models that are not Anthropic's through OpenRouter | The help repeats OpenRouter's warning; `model` is the user's choice; P1 tries one model of another provider |
| Costs: a premium request per Copilot prompt, OpenRouter's billing | The help names them, with each agent's account it draws on |
| Kimi needs Node.js 24.15 and glibc | The install hint and the devcontainer example say so |

---

## 15. Revision History

| Date | Change |
|---|---|
| 2027-01-01 | First draft, with OpenRouter added at the user's request |
| 2027-01-01 | Revised after the plan review; [Responses to the Review](#responses-to-the-review) lists the changes |
| 2027-01-01 | P3 done: variables reach processes on SSH hosts on the wrapper's standard input ([§6.6](#66-variables-on-ssh-hosts)), recorded as F12 in the security review |
| 2027-01-01 | P2, P4, P5, and P6 built, with the presets as the providers document them and P1 still to run; the providers' terms recorded in [§4.5](#45-terms-for-third-party-clients-p0) for the maintainer's review; `:tab split` replaced by `CTRL-W T`, since guru has no `:tab` modifier |
| 2027-01-01 | Fixes for the code review ([`code_reviews/more-agents.md`](../code_reviews/more-agents.md)): a write chosen over unsaved changes, and a restore, wait for another session's save of the file; keeping another session's changes says whose they are; the agent's sign-in descriptions and local names are shown visibly; `api_key` refuses spaces and `model` spaces around it; configuration errors name the key's line; review tab pages are found by session, turn, and file; P7 waits for P0 and P1 before the branch is merged |

---

## Appendix A. Sources

Checked on 2027-01-01. P0 and P1 check them again.

- Codex ACP adapter: <https://github.com/agentclientprotocol/codex-acp>; the archived
  <https://github.com/zed-industries/codex-acp>.
- Codex sign-in: <https://developers.openai.com/codex/auth>.
- Copilot CLI's ACP server:
  <https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server>; the preview's
  announcement:
  <https://github.blog/changelog/2026-01-28-acp-support-in-copilot-cli-is-now-in-public-preview/>.
- Copilot CLI's install and sign-in:
  <https://docs.github.com/en/copilot/how-tos/set-up/install-copilot-cli>,
  <https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/authenticate-copilot-cli>.
- Kimi Code CLI's ACP server:
  <https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-acp.html>; the CLI:
  <https://github.com/MoonshotAI/kimi-code>; the archived Python CLI:
  <https://github.com/MoonshotAI/kimi-cli>.
- Terms checked in P0 ([§4.5](#45-terms-for-third-party-clients-p0)): OpenAI's Terms of Use,
  <https://openai.com/policies/row-terms-of-use/>; Codex with a ChatGPT plan,
  <https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan>; Codex's
  authentication, now at <https://learn.chatgpt.com/docs/auth>; GitHub's ACP server,
  <https://docs.github.com/en/copilot/reference/acp-server>, and Pre-release License Terms,
  <https://docs.github.com/en/site-policy/github-terms/github-pre-release-license-terms>; Kimi
  Code's documents, <https://www.kimi.com/code/docs/>, its membership page,
  <https://www.kimi.com/code/docs/kimi-code/membership.html>, and its guide to IDEs,
  <https://www.kimi.com/code/docs/kimi-code-cli/guides/ides.html>; OpenRouter's Terms of
  Service, <https://openrouter.ai/terms>, and its guide to Claude Code,
  <https://openrouter.ai/docs/guides/claude-code-integration>.
- OpenRouter with Claude Code:
  <https://openrouter.ai/docs/cookbook/coding-agents/claude-code-integration.md>; with Codex:
  <https://openrouter.ai/docs/cookbook/coding-agents/codex-cli.md>; keys:
  <https://openrouter.ai/docs/api-reference/authentication.md>; routing and data policies:
  <https://openrouter.ai/docs/guides/routing/provider-selection.md>.

---

## Plan Review (2027-01-01)

### Executive Summary

This is a clean, disciplined plan that builds naturally on `guru`'s ACP architecture and the
`agent-protection` boundary. Requiring an explicit agent choice (D1/D2), keeping presets as
installed-only data with no auto-downloads or auto-approve flags (D3/D5), modeling OpenRouter
as a gateway rather than an in-editor HTTP client (D11), validating every provider against
real binaries and terms before writing presets (P0/P1/D19), and closing the multi-agent gaps
(per-tab sessions, per-session unsaved-change ownership, and session-qualified review tabs)
are all sound design choices.

Cross-checking the plan against the current codebase (`src/core/agent/config.rs`,
`src/config/agents.rs`, `src/config/project.rs`, `src/core/editor/agent.rs`,
`src/core/editor/agent_edit.rs`, `src/core/editor/shell.rs`, `src/acp/service.rs`,
`src/env/ssh.rs`, `src/env/posix.rs`, and `src/env/container.rs`) identified **0 Critical**,
**3 High**, **3 Medium**, and **2 Low** issues to address before P1/P2:

| # | Severity | Finding |
|---|---|---|
| [H-1](#h-1-ssh-agent-spawns-expose-openrouter-api_key-and-environment-secrets-on-the-remote-command-line) | High | `SshEnv::spawn_process` passes `AgentConfig::environment` via `posix::wrapped` (`argv`), exposing `[gateways.openrouter].api_key` and API tokens on remote `sh` command lines on SSH hosts — contradicting §5.4 and §7 |
| [H-2](#h-2-sign_in-exit-status-handling-shellpurpose-routing-and-command-validation) | High | `shell_done` runs the follow-up action on non-zero sign-in exits (looping `AuthRequired` on cancelled login); `:Agent login` needs active-turn/state guards; `sign_in` needs non-empty/no-NUL validation and clearing when `command` is overridden |
| [H-3](#h-3-multi-agent-write-safety-bind-mount-mirrors-queued-saves-and-user-edits-after-failed-saves) | High | Converting `agent_changed` to a per-session map must also update bind-mount mirror checks (`agent_changed_mirror`), serialize concurrent queued saves from two sessions to the same buffer, and clear ownership on manual user edits |
| [M-1](#m-1-configuration-parsing-key-availability-tracking-and-contract-edge-cases) | Medium | `model` validation must check the effective gateway (including `openrouter` preset); `AgentsConfig::new` contract panics when no OpenRouter key is set; `Editor` needs a secret-free `configured` flag for missing-key refusal and `:Config reload`; overriding `command` should clear `sign_in`/`gateway_style` |
| [M-2](#m-2-multi-agent-ux-completion-tab-headers-and-picker-clarity) | Medium | `:Agent show {arg}` numeric-vs-name precedence, updating headers across all tabs, `SUBCOMMANDS` + `:Agent show` completion, picker hint for missing gateway keys, and review-tab deduplication |
| [M-3](#m-3-security-and-provider-checks-for-p1-and-p3) | Medium | Never echo invalid `api_key` in `ConfigError`; test empty-string `ANTHROPIC_API_KEY=""` propagation; verify agent-tool env inheritance and CLI credential file permissions in P1 |
| [L-1](#l-1-contract-placement-and-login-on-ended-sessions) | Low | Keep `requires` contracts on public module boundaries (rather than private `agent_new`), and clarify `:Agent login` on `Failed`/`Ended` sessions |
| [L-2](#l-2-minor-plan-consistency-polish) | Low | Confirm `make_visible` on picker/review titles and `SUBCOMMANDS` help-tag coverage |

---

### Detailed Findings

#### H-1: SSH agent spawns expose OpenRouter `api_key` and `environment` secrets on the remote command line

- **Plan sections:** §5.4, §6.1, §7 (Security)
- **Codebase Finding:** §5.4 and §7 state that `[gateways.openrouter].api_key` reaches the
  agent *"through the container engine's environment, never on a command line."* That holds for
  containers ([container.rs](file:///workspaces/guru/src/env/container.rs#L1731) uses
  `posix::wrapped_inheriting` with `-e NAME`), **but not for SSH hosts**:
  - [ssh.rs](file:///workspaces/guru/src/env/ssh.rs#L1337-L1342) calls `posix::wrapped(command)`
    ([posix.rs](file:///workspaces/guru/src/env/posix.rs#L182-L186)), which passes every entry
    of `AgentConfig::environment` — including `ANTHROPIC_AUTH_TOKEN=sk-or-v1-...`,
    `OPENAI_API_KEY`, and `COPILOT_GITHUB_TOKEN` — as **command-line arguments** to the remote
    `sh` process.
  - On a shared SSH host, any local user running `ps` (or process-accounting / shell logs) can
    read the API key directly from the remote `sh` `argv`. `agent_sign_in`
    ([agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1622-L1626)) already withholds
    `environment` on `ssh -t` for this exact reason, but normal `spawn_process` on SSH does
    not.
- **Recommendation:** Update §5.4 and §7 to address SSH hosts explicitly:
  - Either deliver `environment` secrets to `SshEnv::spawn_process` off the command line (e.g.,
    writing assignments over a short framed stdin preamble read by the wrapper before `exec`,
    or via a `0600` temp file removed before `exec`), **or**
  - Refuse (or require explicit confirmation / withhold) sending `[gateways.<name>].api_key`
    (and warn for `environment` secrets) on SSH hosts until SSH secret delivery is off `argv`,
    recommending configuring credentials directly on the SSH host instead.

#### H-2: `sign_in` exit-status handling, `ShellPurpose` routing, and command validation

- **Plan sections:** §5.3, §6.1, §6.3, §8 P4
- **Codebase Findings ([shell.rs](file:///workspaces/guru/src/core/editor/shell.rs#L449-L515),
  [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L593-L635,L1611-L1669)):**
  1. **Non-zero exit status from `sign_in`:** In `shell_done` (`shell.rs:483-508`), a command
     that runs and exits non-zero (e.g., user cancels `copilot login --device-code` or `codex
     login --device-auth`, or the binary is not found) returns `Ok(ShellOutcome)` with a
     non-zero status. Today `agent_signed_in` runs unconditionally on `Ok(outcome)`. For
     `sign_in`, restarting the agent after a failed/cancelled login will immediately re-enter
     `AuthRequired` in a loop. Check the exit status before restarting; on non-zero exit, keep
     the session in `SigningIn`/`Failed` and report that sign-in did not complete (`:Agent
     login` or `:Agent restart` tries again).
  2. **Distinguishing protocol terminal auth vs `sign_in` restart:** `ShellPurpose::AgentAuth`
     currently always invokes `AgentCommand::Authenticate`. Add an explicit follow-up enum
     (`Authenticate(String)` vs `Restart`) so `sign_in` restarts the agent while protocol
     terminal methods continue calling `Authenticate`. Also specify `:Agent login` behavior on
     a `Ready` session: refuse while a turn is running or another shell job is active, and
     confirm in P1 whether re-running a protocol terminal method on an already-`Ready` session
     should restart or call `Authenticate`.
  3. **Validating `sign_in` in `config/agents.rs`:** Validate `sign_in` as a **non-empty** list
     of strings whose first element (program name) is non-empty and where no element contains
     `'\0'` (mirroring `command` + `args` validation in
     [agents.rs](file:///workspaces/guru/src/config/agents.rs#L144-L160)). If a user wants to
     disable a preset's `sign_in`, specify whether `sign_in = []` clears it or is an error.

#### H-3: Multi-agent write safety — bind-mount mirrors, queued saves, and user edits after failed saves

- **Plan sections:** §5.5, §6.5, §8 P5
- **Codebase Findings ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L123,L228-L265,L388-L392,L495-L505,L705-L715)):**
  1. **Bind-mount local mirror ownership (`agent_changed_mirror`):** `agent_changed_mirror`
     (`agent_edit.rs:228-233`) currently checks `!self.agents.edits.agent_changed.contains(&mirror)`
     on the local mirror buffer of a container bind mount, and `agent_follow_mirror` inserts
     `local` into `agent_changed`. When `agent_changed` becomes `HashMap<BufferId, SessionId>`,
     `agent_changed_mirror` must also take the writing `session` and treat a modified mirror
     owned by a *different* session as a conflict (naming that session in `Question::Keep`),
     and `agent_follow_mirror` must record the writing `session` as the mirror's owner.
  2. **Concurrent saves to the same buffer from two sessions:** In `agent_save_finished`
     (`agent_edit.rs:705-715`), if session A's write to `foo.rs` is in flight (`saving`) while
     session B's write to `foo.rs` is approved and queued in `saves`, B overwrites the buffer
     and `agent_changed[foo]` before A's save completes, so A's `Save` completion can misreport
     `Reply::Written` or clear mirror state prematurely. Serialize writes to a buffer that
     already has an active/queued save from another session (e.g., hold B's write in `waiting`
     or queue before mutating the buffer until A's save finishes).
  3. **User edits over an agent's failed save:** Ensure that whenever the user edits a buffer
     in `agent_changed` (after a failed save), `agent_changed.remove(&buffer)` clears agent
     ownership so a subsequent write from that same agent does not overwrite the user's new
     edits without asking.

#### M-1: Configuration parsing, key-availability tracking, and contract edge cases

- **Plan sections:** §5.4, §6.1, §6.2, §6.6, §6.7
- **Issues (verified against [config.rs](file:///workspaces/guru/src/core/agent/config.rs#L229-L280),
  [agents.rs](file:///workspaces/guru/src/config/agents.rs#L130-L205), and
  [project.rs](file:///workspaces/guru/src/config/project.rs#L25)):**
  1. **`model` validation on the `openrouter` preset:** §5.4's own example shows
     `[agents.openrouter]` setting `model = "..."` *without* repeating `gateway = "openrouter"`.
     Make sure `config/agents.rs` validates `model` against the **effective** gateway (the
     table's `gateway` OR the resolved preset's `gateway`), not just the raw table's field.
     Validate `model` as a non-empty string with no control characters (`'\0'`, `'\n'`, `'\r'`).
  2. **`AgentsConfig::new` postcondition vs unconfigured OpenRouter key:** §6.6 states the
     contract *"an agent with a gateway holds the gateway's variables in its environment unless
     its table replaced them."* Because `openrouter` is a built-in preset and most users will
     not have `[gateways.openrouter].api_key` set, `AgentsConfig::default()` will fail this
     postcondition unless qualified as *"when that gateway has a configured key."*
  3. **Tracking missing gateway keys without passing secrets into `Editor`:** `Editor` receives
     `AgentsConfig` via `ConfigUpdate` (not `GatewaysConfig`), yet §6.2 checks for a missing
     gateway key in `agent_new`. Store a secret-free `configured: bool` (or `key_set: bool`)
     flag on `GatewayUse` inside `AgentConfig` so `agent_new` and `PickerSource::Agents` know
     immediately whether the key is present (including after `:Config reload`) without putting
     `GatewaysConfig` or raw keys in `Editor`.
  4. **Overriding `command` on a preset:** Today (`config.rs:247-250`), changing `command` on a
     preset clears `install_hint`. It should likewise clear the preset's `sign_in` (unless
     explicitly set in the table) and `gateway_style` so guru does not run `codex login` or
     inject Anthropic env vars for an unrelated binary.
  5. **Unsetting preset environment variables & `[gateways]` in `project.rs`:** Confirm in P1
     whether `NO_BROWSER = ""` disables `codex-acp`'s browser hiding if a user ever wants to
     override it (since D6 merges keys rather than replacing the map). Add `"gateways"` to
     `RESTRICTED_SECTIONS` in `src/config/project.rs` and test that an approved
     `.guru/config.toml` preserves the user's `[gateways]` table.

#### M-2: Multi-agent UX, completion, tab headers, and picker clarity

- **Plan sections:** §5.1, §5.3, §5.5, §6.2, §6.4
- **Issues:**
  1. **`:Agent show {arg}` precedence:** `is_plain_name` allows all-digit agent names (e.g.,
     `[agents.1]`). Define deterministic resolution in `:Agent show {arg}`: parse as a
     `SessionId` first (matching existing sessions), else match the latest session of the agent
     named `{arg}`, and emit a clear error when none exists (`guru: no session for agent {arg}`).
  2. **Updating headers across all tab pages:** When session #2 starts waiting for a question or
     answers one, refresh the header of *every* visible/open transcript buffer (or recompute on
     tab switch) so switching to another tab page never displays stale waiting notices. Also
     specify `:tab split` behavior for `TabPage::agent_shown`.
  3. **Completion & `SUBCOMMANDS`:** Add `"agents"` and `"login"` to `SUBCOMMANDS` in
     `src/core/editor/agent.rs` (with `{#:Agent-agents}` and `{#:Agent-login}` tags for
     `every_guru_subcommand_has_a_help_tag`), and extend `:Agent show <Tab>` completion in
     [cmdcomplete.rs](file:///workspaces/guru/src/core/editor/cmdcomplete.rs#L459) to offer active
     agent names in addition to session IDs.
  4. **Picker hint for unconfigured gateways:** In `PickerSource::Agents`, annotate `openrouter`
     (or any agent with `gateway` and `!configured`) with e.g. `(needs api_key)` so users see
     before selecting it that `[gateways.openrouter]` is not yet configured.
  5. **Review tab naming:** Deduplicate review buffers by `(session, turn, location)` and pass
     `agent` and `file` through `make_visible` when constructing `[before {agent} #{session}
     turn {turn}] {file}`.

#### M-3: Security and provider checks for P1 and P3

- **Plan sections:** §4.1–§4.4, §5.4, §6.1, §7, §8 P1
- **Issues:**
  1. **Never echo `api_key` in `ConfigError`:** In `config/gateways.rs`, ensure invalid-key
     diagnostics never format the raw value (e.g., report `"must be a non-empty string without
     control characters"` rather than quoting the rejected value).
  2. **Test empty-string env vars (`ANTHROPIC_API_KEY = ""`):** OpenRouter's Claude Code setup
     depends on `ANTHROPIC_API_KEY` being *explicitly set to the empty string* to prevent
     falling back to Anthropic auth. Add explicit tests in P3/P4 verifying that empty-string
     values survive `AgentsConfig` merging, `CommandSpec`, and `ContainerEnv` (`-e NAME` with
     empty value) rather than being dropped.
  3. **Agent child-process env inheritance & credential file permissions:** Note in §7 that
     while guru's own ACP terminal runner keeps `AgentConfig::environment` off terminals it
     spawns, an agent's *internal* shell/tool processes inherit its process environment
     (including `ANTHROPIC_AUTH_TOKEN`). In P1, also check the file modes written by `codex
     login` (`~/.codex/auth.json`) and `copilot login` (`~/.copilot/config.json`) inside the
     devcontainer and document any overly permissive modes in `runtime/doc/agent.md`.

#### L-1: Contract placement and `:Agent login` on ended sessions

- **Plan sections:** §5.3, §6.3, §6.6
- **Notes:**
  - `agent_new` is a private `Editor` method; placing `requires(!name.is_empty())` on it adds
    internal contract boilerplate when `ex_agent` already validates arguments and `agent_new`
    already checks `self.agents.config.get(name)`. Keeping contracts on public module
    boundaries (`AgentsConfig::new`, `gateway::variables`) aligns better with AGENTS §7.1.
  - Clarify in §5.3 / §6.3 that `:Agent login` also works on a `Failed` or `Ended` session
    (e.g., one that failed to start for missing credentials), running `sign_in` (or saved
    terminal `auth_methods`) and restarting the session on success.

#### L-2: Minor plan consistency polish

- Ensure all picker items and transcript notes naming agent names, gateways, or file paths run
  through `make_visible` (consistent with `agent_pane_hostile_text.snap`).
- In §9/§10, confirm `every_configuration_key_has_a_help_tag` covers the new `[gateways]`
  section and the four new `[agents.<name>]` keys (`preset`, `sign_in`, `gateway`, `model`).

---

### Review of Proposed Decisions (§11)

- **D1–D5, D8–D10, D12–D20:** Clear, well-motivated, and aligned with `guru`'s architecture
  and security model. Recommend accepting as proposed (incorporating **H-2**, **H-3**, and
  **M-1**).
- **D6 (Environment merge):** Good default; verify in P1 whether overriding `NO_BROWSER` with
  `""` works if a user ever wants to unset it, and ensure empty-string values
  (`ANTHROPIC_API_KEY = ""`) are explicitly tested (**M-3**).
- **D7 (`sign_in` + restart):** Sound, provided non-zero exit status stops the restart loop
  (**H-2**).
- **D11 (OpenRouter gateway):** Strong architectural fit, provided SSH secret exposure on
  `argv` (**H-1**) is resolved or explicitly guarded before shipping.

---

### Responses to the Review

Each finding was checked against the code before the plan was changed. All hold, most as the
review states them. Where the code differs from a finding, the response says so, and the list
after the table gathers those corrections. Answering the review also turned up problems that it
did not name; the second list gives them.

| Finding | Response | Where the plan answers it |
|---|---|---|
| H-1 | Agreed, with the first of the review's choices. The wrapper reads variables from its standard input on every SSH host, for agents and language servers alike, so that no value is an argument of any process there; a value may hold line breaks or be empty. This is a phase of its own, P3, which the presets and gateways need (D21). The review's other choice, refusing keys on SSH hosts, would leave `environment` and language servers' variables exposed. Commands given the terminal (`ssh -t`) still get none ([Q9](#12-open-questions-and-later-work)) | [§3.2](#32-problems-found-while-planning) item 10, [§5.4](#54-openrouter), [§6.6](#66-variables-on-ssh-hosts), [§7](#7-security), [§14](#14-risks); D21; P3 |
| H-2 | Agreed. (1) Only an exit status of 0 goes on, for terminal methods and `sign_in` alike; otherwise the transcript says the sign-in did not finish, and nothing is sent or restarted (D22). (2) `ShellPurpose::AgentAuth` carries `AfterSignIn::Open(method)` or `AfterSignIn::Restart`. `:Agent login` is refused while the session starts, while a turn runs, and while a shell command runs; on a ready session it restarts the agent after a success, which P1 confirms with Kimi (D7). (3) `sign_in` is a list of strings without NUL whose first is not empty, and `sign_in = []` removes a preset's (D26) | [§5.3](#53-signing-in), [§6.1](#61-configuration), [§6.3](#63-signing-in); D7, D22, D26; P1, P4, P5 |
| H-3 | Agreed, with a correction to part 2. (1) Mirrors record the session whose save put text in them, and a mirror holding another session's unsaved text asks. (2) A write waits while another session's save of the buffer runs or is queued. (3) An agent's change is its session's only while the buffer is at the revision its write left, so an edit or undo of the user's makes it the user's, with no hook on every edit (D24) | [§3.2](#32-problems-found-while-planning) items 4 and 12, [§5.5](#55-several-agents-in-one-project), [§6.5](#65-writes-of-several-sessions); D24; P6 |
| M-1 | Agreed. (1) `gateway` and `model` are checked on the agent as built, in `config/mod.rs`, which keeps the line and key path; `model` is non-empty without control characters. (2) The postcondition holds for an agent whose gateway has a key. (3) `GatewayUse::key_set` tells `agent_new` and the picker, and follows `:Config reload`. (4) A `command` of another program drops the preset's `sign_in` and gateway style with its install hint; a command with the preset program's file name, such as a full path, keeps all three (D23), so that a full path still works with a gateway. (5) P1 checks `NO_BROWSER=""`; `gateways` joins `RESTRICTED_SECTIONS`, with a test that an approved project configuration keeps the user's `[gateways]` | [§5.4](#54-openrouter), [§6.1](#61-configuration), [§6.2](#62-starting-without-a-default), [§6.7](#67-contracts); D6, D14, D23; P1, P4 |
| M-2 | Agreed. (1) A session number first, then an agent's name, then `guru: no session of agent {name}` (D25). (2) `agent_headers` makes every session's header again when a question is asked or answered; a new tab page shows the session its window holds, so `:tab split` in the pane keeps it. (3) `agents` and `login` join `SUBCOMMANDS` with their help tags, and `:Agent show` completes agent names. (4) The picker says `(needs api_key)`. (5) One review buffer for each session, turn, and file, named through `make_visible` | [§5.1](#51-starting-an-agent), [§5.5](#55-several-agents-in-one-project), [§6.2](#62-starting-without-a-default), [§6.3](#63-signing-in), [§6.4](#64-sessions-and-tab-pages), [§6.5](#65-writes-of-several-sessions); D25; P2, P5, P6 |
| M-3 | Agreed. (1) `api_key` errors give the key path and the rule, never the value, and a test checks the message. (2) Empty values are kept through the merge, `CommandSpec`, the container engine's `-e NAME`, and the SSH wrapper, each with a test; P1 checks that the Claude adapter sees an empty `ANTHROPIC_API_KEY` as set. (3) [§7](#7-security) says that an agent's own commands inherit its keys; P1 records the credential files' modes, and the help names any that others can read | [§4](#4-the-providers), [§5.4](#54-openrouter), [§6.1](#61-configuration), [§6.9](#69-errors), [§7](#7-security); P1, P3, P4 |
| L-1 | Agreed. `agent_new` has no contract; `gateway::variables` gets a `requires` for its key, with a release-contract case. `:Agent login` works on `Failed` and `Ended` sessions, and on a `SigningIn` one, whose waiting question it answers | [§5.3](#53-signing-in), [§6.3](#63-signing-in), [§6.7](#67-contracts); P5 |
| L-2 | Agreed. Names, command lines, and paths in picker items, notes, and review tab page names go through `make_visible`, with rendering tests beside `agent_pane_hostile_text`. `every_configuration_key_has_a_help_tag` gets `gateways.x`, and every new key a help tag | [§6.1](#61-configuration), [§6.2](#62-starting-without-a-default), [§9](#9-test-plan); P2, P4, P6 |
| Decisions | D1 to D5, D8 to D10, and D12 to D20 stay as proposed. D6 now keeps empty values and says a preset's variable can be replaced but not removed. D7 restarts only after a success (D22). D11 ships after D21. D21 to D26 are new | [§11](#11-decisions) |

Where the code differs from the findings:

- H-1: the values are not on the user's machine's command line. guru reaches SSH hosts through
  `openssh`'s native multiplexing, which sends the command over the control socket; the
  arguments are on the host, in the remote `sh`'s arguments and in the command line that `sshd`
  gives the user's login shell. `agent_sign_in` withholds the environment for another reason:
  `ssh -t` is a process on the user's machine, whose arguments every user of that machine can
  read.
- H-2, part 2: the follow-up of a terminal method sends no `authenticate` request. The service
  opens the session again (`acp/service.rs`), as design §16.3 says, so the plan names it
  `AfterSignIn::Open`.
- H-3, part 2: a save that finishes while another of the same buffer is queued does not clear
  the mirrors early (`agent_mirrors_saved` waits for the last save), and keeps `agent_changed`
  (`agent_save_finished`); A's `Reply::Written` is right, since A's text was written. The gap is
  elsewhere: B's write is not asked about, because the buffer's change counts as an agent's
  ([§3.2](#32-problems-found-while-planning) item 4). Writes still wait, as the review asks, so
  that B asks only when A's save fails.
- M-1, part 3: the editor already holds secrets. `AgentConfig::environment`, values included,
  reaches it in `AgentsConfig` today, and a gateway's variables go there too, which is how they
  reach the service. `key_set` is needed anyway, because an agent whose gateway has no key has no
  variables to look for.

Problems the review did not name, found while answering it:

- Language servers' `[language_servers.<name>] environment` reaches an SSH host on the same
  command line, and `runtime/doc/lsp.md` says nothing about where the values go; P3 fixes both.
- `CommandSpec` derives `Debug`, which would print variables' values. No error or log line
  formats one today; [§6.6](#66-variables-on-ssh-hosts) records the rule.
- The conformance suite's `check_processes` starts no process with variables, so nothing checks
  that any environment delivers them; P3 adds the check.
- `:Agent login` on a session waiting in the sign-in question would run a second sign-in beside
  the question's; it now answers the question.
- Changing `command` to a full path of the preset's own program drops its install hint today;
  D23 keeps it, as it keeps `sign_in` and the gateway style.
