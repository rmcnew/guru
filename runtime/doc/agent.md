# The agent pane {#agent} {#agent.md} {#ai-agent}

guru talks to AI coding agents with the Agent Client Protocol (ACP, version 1). An agent is a
program that guru starts in the project, in a container or on an SSH host and never on this
machine ([agent-hosts](#)): you write to it in a prompt, it answers in a transcript, and it
reads files, writes files, and runs commands with your permission. guru installs no agent and
sends nothing anywhere itself; the agent's program does.

```
┌──────────────────────────────────┬─────────────────────────────────┐
│ src/main.rs                      │ ## You (1)                      │
│                                  │ Add a --verbose flag            │
│                                  │                                 │
│                                  │ ## Agent                        │
│                                  │ I'll add the flag to the parser │
│                                  │                                 │
│                                  │ ▸ Edit src/args.rs  [completed] │
│                                  │   diff /p/src/args.rs  +4 -1    │
│                                  │ claude #1: ready                │
│                                  │ explain the change              │
│                                  │                                 │
│ src/main.rs                      │ Prompt (<CR> sends)             │
└──────────────────────────────────┴─────────────────────────────────┘
```

## Starting an agent {#agent-start}

#### `:Ag[ent] new {name}` {#:Agent} {#:Ag} {#:Agent-new}

Starts a session of agent `{name}` ([agent-presets](#)). The agent runs in the tab page's
working directory, the project root, and in its environment, which must be an SSH host or a
container ([remote-cwd](#)): in a local working directory, guru shows an error and starts
nothing ([agent-hosts](#)). The pane opens on the right, two fifths of the screen wide (from 30
to 80 columns): the transcript above, the prompt below, where the cursor goes. Names complete
with `<Tab>`.

There is no default agent: without a name, `:Agent new` starts nothing and lists the agents
there are:

```
guru: :Agent new needs an agent: antigravity, claude, codex, copilot, kimi, openrouter
```

Each session is one process of the agent's. Sessions end when guru exits; their transcripts are
not kept.

#### `:Agent agents` {#:Agent-agents}

Picks an agent to start, with the picker ([picker](#)): each line gives the agent's name, its
command line, and the gateway its models come through, if any ([agent-openrouter](#)). An
agent whose gateway has no key says so, `(needs api_key)`, and does not start until it has
one. Picking an agent starts it, as `:Agent new {name}` does. `<Leader>an` does the same.

#### `:Agent toggle` {#:Agent-toggle}

Closes the pane in the tab page, or opens it on the tab page's session, or on the session shown
last in any tab page, or, if there is none, opens the picker of agents ([:Agent-agents](#)).
`:Agent` alone and `<Leader>aa` do the same.

#### `:Agent sessions` {#:Agent-sessions}

Picks a session to show, with the picker ([picker](#)). Each line gives the session's number,
its agent, its state, how many of its turns wait for review, and its project:

```
1: claude (ready, 1 turn to review) in container://app/workspaces/app
2: codex (● working) in container://app/workspaces/app
```

#### `:Agent show {n}` {#:Agent-show}

Shows session `{n}` in the pane. `:Agent show {name}` shows the latest session of agent
`{name}`, so `:Agent show codex` is enough with one session of Codex. A word that is a session's
number is read as one first, even when an agent has that number as its name; otherwise it is an
agent's name (`guru: no session of agent codex` when it has none). Session numbers and the
names of agents that have sessions complete with `<Tab>`.

#### `:Agent stop` {#:Agent-stop}

Stops the agent's process and the commands it runs. The transcript stays.

#### `:Agent restart` {#:Agent-restart}

Starts the agent of the session again: after it stopped or exited, or, while it runs, after
stopping it. An agent that can load or resume a session continues the conversation; guru says
so in the transcript, and starts a new conversation when the agent cannot.

#### `:Agent login` {#:Agent-login}

Signs you in to the session's agent ([agent-sign-in](#)): it runs the sign-in the agent offers
in the terminal, if it offered one, or else the agent's `sign_in` program
([config-agents.sign_in](#)), in the terminal, where the agent runs. When it succeeds, guru
starts the agent again, so that it reads the new credentials; an agent that can load its
session continues the conversation, as after `:Agent restart`. It works on a session that is
ready, waits for you to sign in (it answers that question), failed, or ended, so that an agent
that could not start for want of credentials can be signed in and started. It is refused while
the agent starts, while a turn runs (`guru: the agent is working; :Agent cancel stops it`), and
while a shell command runs. An agent with neither gets:

```
guru: agent kimi has no sign-in program: set sign_in in [agents.kimi]
```

#### `:Agent log` {#:Agent-log}

Shows the end of what the agent wrote to its standard error (up to 256 KiB), where agents
report their own problems.

#### `:Agent help` {#:Agent-help}

Opens this help page.

## Where agents run {#agent-hosts}

Agents run only in a container or on an SSH host, never on the machine guru runs on. An agent
runs programs that read and write files with your access: on this machine, it could read your
credentials, change your files, and change guru's own settings and the projects you trust.
There, it reaches only what the container or the host gives it.

The working directory of the tab page decides where an agent runs, as it decides where shell
commands run, not the file you edit. To run an agent for a project:

- in its devcontainer: `:Container up` in the project starts it and opens a tab page there
  ([:Container-up](#)); `:Container attach {name}` opens a running container;
- on an SSH host: `:Remote ssh {host}` opens a tab page in the home directory there
  ([:Remote-ssh](#)); `:tcd` moves it to the project.

In a local working directory, `:Agent new`, `:Agent agents`, `<Leader>an`, and `:Agent toggle`
show an error and start nothing, before any picker opens:

```
guru: agents run only in a devcontainer or on an SSH host: open the project with :Container up or :Remote ssh
```

Opening a remote file does not change the working directory. When the current file is remote
and the working directory local, the error names the command that moves the tab page to the
file's directory:

```
guru: the working directory is local (/home/me); :tcd container://app/workspaces/app runs agents in container://app
```

No setting lets an agent run on this machine. An agent's commands and the program that signs
you in to it ([agent-sign-in](#)) run where the agent runs. A user who runs guru itself inside
a container runs agents in another container, such as a devcontainer started with Podman in
it, or on a host.

## The check before an agent starts {#agent-host-check}

Before it starts an agent, guru checks the container or host the agent would run in. A check
that cannot run, because the engine's report is unreadable or the host does not answer within
15 seconds, refuses (`could not check how container://app is isolated: ...`). A check that
ran is not repeated while the connection lasts; a new connection is checked again, and so is
one whose check could not run.

**Containers.** An agent runs only in a devcontainer: a container the Dev Containers CLI made,
which carries its `devcontainer.local_folder` or `devcontainer.config_file` label. The project
folder is the folder that label names, when the container mounts exactly that folder. guru
reads the container's settings and every mount from the engine, and compares each mount's
source with this machine's paths, through symbolic links, also links to paths that do not
exist yet. A named volume that binds a directory of this machine, or mounts a disk or an
image file of it, counts as a mount of that path; one of a network share makes the check fail,
since the share may be served from this machine.

A container that gives the agent control of this machine is refused, and the transcript lists
why, one line each:

- it mounts `/`, your home directory, or a directory that holds it;
- it mounts any part of guru's configuration, state, data, cache, or runtime directories, even
  one file, or a directory that holds one;
- it mounts a socket that starts programs here, or a directory that holds one or is inside
  one: a container engine's (Podman, Docker, containerd, also those `DOCKER_HOST` and
  `CONTAINER_HOST` name), your D-Bus session bus, or your systemd's.

A container whose settings weaken its isolation without handing over control runs an agent
only once you say so: privileged mode, the host's processes, network, or IPC namespace, added
capabilities, host devices, relaxed security options (`seccomp=unconfined`,
`label=disable`, ...), a mounted socket, your SSH keys or SSH agent, a host path guru could
not resolve, and host files outside the project folder. guru asks, with "Refuse" first, which
`<Esc>`, `<CR>`, and `CTRL-C` pick:

```
container://app weakens its isolation from this machine:
  - it is privileged
  - it shares the host's network
An agent there may reach this machine with your access.
[R]efuse, (S)tart anyway:
```

The question lists up to eight reasons, fewer on a short screen; the transcript lists them
all. "Start anyway" is remembered for that container, by the id its engine gave it, until guru
exits: a container made again, even under the same name, is asked about again. Refusing marks
the session failed. A container engine set to share the host's network or IPC namespace with
every container (`netns="host"` or `ipcns="host"` in `containers.conf`) makes every container
it starts one that guru asks about.

**SSH hosts.** guru checks that the host is not this machine reached as you, and does not
share your home directory or guru's directories with it, such as through a network file
system. It makes a private file holding a random token in guru's directory of SSH control
sockets, in your home directory (unless it cannot be written), and in guru's state and
configuration directories, and asks the host to read the same paths. A host that reads back a
token is refused, and so is a host the check cannot run on. The files are removed afterwards;
files left behind by a guru that was stopped during a check are removed when guru starts, once
they are an hour old. Every connection guru makes forwards nothing ([remote-forwarding](#)), so an
agent on a host cannot use your SSH keys or reach this machine through it. For agents, use an
account of their own on the host, which holds only what they need.

**Files open on both sides of a mount.** A file in a container's verified bind mount
([remote-container](#)) can be open twice: in the container, where the agent writes it, and on
this machine, under its local name. Unsaved changes in the local buffer count as yours: a
prompt waits for them ([agent-clean-start](#)), an agent's write to the file asks which version to
keep, and rejecting a turn asks before it restores the file. Each text the agent writes, or a
reject restores, goes into the local buffer too, as one change that `u` takes back (over
changes of yours, only once you choose the agent's version), and once the file is written the
buffer matches it, with no question about a change made by others. Until then, or if the save
fails, that text is the agent's, not yours. When an agent's command ends, guru checks these
local buffers too, and a file a rejected turn deletes takes its local buffer with it. An agent
that reads the file gets the local buffer's text when no buffer in the container holds it.
`:Agent add` in the local buffer attaches the file under its container path; a file the agent
cannot reach goes with its text and its name.

## The transcript and the prompt {#agent-pane}

The transcript is a read-only Markdown buffer: what you sent, each under `## You (N)` with
its turn number, the agent's answers under `## Agent`, its thinking as quotes, its plan, its
tool calls as `▸ title  [status]` with the files they touch and the changes they make, the
commands it runs with their output, and guru's notes (`> guru: …`). Everything Vim does in a
read-only buffer works there: search, yank, folds. A window whose cursor is on the last line
of the transcript follows it as it grows; one you moved back stays where it is. Text from the
agent is shown as text: control characters and direction overrides are shown visibly, never
sent to the terminal.

The transcript and the prompt belong to their session: `:bdelete` and `:bwipeout` do not end
it, and guru makes them again, the transcript whole. What you search for or type in them stays
out of the histories guru keeps between sessions, as for files on the persistence skip list
([persist-skip](#)).

The transcript window's status line is the session's header: the agent, the session's
number, the agent's mode, and the state, as in `claude #1 [code]: ready`. The state is
`starting`, `signing in`, `ready`, `● working` while a turn runs, `● waiting for you` while the
agent waits for an answer, `failed`, or `ended`. After it, as far as the width allows, come the
other sessions that wait for an answer: `claude #1: ready · codex #2 waiting for you`
([agent-several](#)).
The prompt window's status line lists the context attached to the next prompt.

The prompt is an ordinary buffer: write in it with every Vim command, over as many lines as
you like.

| Key | Where | Does |
|-----|-------|------|
| `<CR>` {#agent-<CR>} | the prompt, in Normal mode | `:Agent send` |
| `<C-c>` {#agent-CTRL-C} | the prompt or the transcript, in Normal mode | `:Agent cancel` |
| `gr` {#agent-gr} | the transcript | `:Agent review` of the turn under the cursor, or of the last turn that changed files |

#### `:Agent send` {#:Agent-send}

Sends the prompt and the context attached to it, and empties the prompt; `u` brings the text
back. One turn runs at a time. {#agent-clean-start} If buffers of files in the project have
unsaved changes, guru asks first, since the agent would read and write the files under them:
`[C]ancel, (S)ave and send, (I)gnore and send`. Buffers on this machine of files in the
container's bind mounts count too ([agent-host-check](#)).

#### `:Agent cancel` {#:Agent-cancel}

Asks the agent to stop the turn. Questions about the turn that wait are answered as
cancelled.

#### `:[range]Agent add` {#:Agent-add}

Attaches the current buffer's file to the next prompt (`<Leader>ac`), or, with a range, those
lines (`:'<,'>Agent add`, or `<Leader>ac` in Visual mode). The agent gets the buffer's text, unsaved changes
included. `:Agent add diagnostics` attaches the buffer's diagnostics from its language
servers ([lsp-diagnostics](#)). A file on this machine in the container's bind mount is
attached under its path in the container; another file the agent cannot reach is sent as its
text with its name.

#### `:Agent mode [{mode}]` {#:Agent-mode}

Without `{mode}`, lists the agent's modes, the current one in brackets; with it, changes the
mode. Agents name their own modes (for example, asking before each edit, or planning
without editing).

## Questions and permissions {#agent-permissions}

An agent asks before it acts, and guru asks you. Questions wait until guru is in Normal mode
with no keys waiting, so that nothing you type for something else answers them, and they are
asked one at a time. The first answer, in brackets, is the safe one: `<Esc>`, `<CR>`, and
`CTRL-C` pick it.

| What the agent does | What guru does |
|---------------------|----------------|
| Asks permission for a tool call | Asks: `[R]eject, 1 …, 2 …`, with the answers the agent offers, numbered, and what each does. `R` picks the agent's answer that rejects the call. Allowing a call that edits, deletes, or moves files allows the turn's writes in the project (an answer that allows such calls from now on: the session's); allowing a call that runs a command lets the agent run one command without asking; allowing any other call allows only it. |
| Reads a file in the project | Answers without asking: from its buffer, unsaved changes included, or from the file, decoded as guru reads files. The lines asked for must be within the file's first `message_limit_mib`. |
| Reads a file outside the project, or in `.git/`, `.guru/`, or `.devcontainer/` | Asks every time: `[R]efuse, (A)llow once` |
| Writes a file in the project | Asks, `[R]efuse, (A)llow once, (S)ession`, unless writes are allowed for the turn, the session, or by `allow_writes` |
| Writes a file outside the project, or in `.git/`, `.guru/`, or `.devcontainer/` | Asks every time, naming the risk: Git's hooks run code, guru's project configuration can run commands, a development container's definition runs commands when it is built |
| Runs a command | Asks, `[R]efuse, (A)llow once, (S)ession`, showing the command and its directory, unless commands are allowed for the session, the call it belongs to was allowed, or `confirm_commands` is `false`. `A` runs this command only; `S` allows the session's commands. |

Where a file is comes from its path with `.` and `..` resolved, and from where its links lead:
a link in the project to a file outside it is outside, and so is a link to a file that does not
exist, since writing it would create the file wherever the link leads. An agent's requests
come only during a turn: outside one, guru refuses them. At most 256 requests of the agents
wait for your answers at a time; guru refuses more at once.

{#agent-writes} A write goes into the file's buffer, read first if needed, as one undo step,
and is saved, in the file's format and without formatting; the directories a new file needs
are made. The agent hears that it succeeded once the file is written. A change whose save
failed stays the agent's, while the buffer holds what the agent wrote: rejecting the turn takes
it back without asking, and the agent's next write replaces it without asking. Once you edit
the buffer, or undo, its changes are yours. If the buffer has unsaved changes of yours, or the
file's buffer on this machine does ([agent-host-check](#)), guru asks which to keep: `[Y]ours,
(A)gent's`. Taking the agent's replaces yours as one undo step, so `u` brings them back. Unsaved
changes of another agent's session are asked about the same way ([agent-several](#)). Changes
of yours saved before a prompt (`(S)ave and send`) are formatted as `:w` formats them.

{#agent-commands} Commands run in the agent's environment, in the project root unless the
agent names another directory, without a shell. Their output shows in the transcript as it
comes; guru keeps the last `output_limit_mib` of it. When a command ends, guru checks the
project's buffers for changes it made to their files, as [:checktime](#) does, and the buffers
on this machine of files in a container's bind mounts ([agent-host-check](#)).

{#agent-sign-in} An agent that needs you to sign in says how, with its own ways numbered,
and after them its `sign_in` program ([config-agents.sign_in](#)), if it has one:

```
Agent copilot (session 2) needs you to sign in. How?
1: copilot login --device-code (in the terminal)
[L]ater, (1):
```

A way that runs in the terminal hands the terminal to the program until it ends. After the
agent's own way, the session opens; after the `sign_in` program, guru starts the agent again,
so that it reads the new credentials. Either happens only when the program exits with status
0: one that fails, is interrupted, or cannot be found starts nothing again, and the transcript
says so (`the sign-in did not finish (exit status 1); :Agent login tries again`).
`[L]ater` leaves the session waiting; `:Agent login` signs in at any time ([:Agent-login](#)).
An agent that offers no way to sign in and has no `sign_in` program does not start, and the
transcript says to set one.

On an SSH host, the sign-in program runs without the agent's `environment`, which `ssh` could
pass only on its command line, where every user of this machine can read it; set those
variables on the host.

## Reviewing changes {#agent-review}

guru keeps each file's content from before the first write of a turn, until you accept or
reject the turn. When a turn that wrote files ends, it asks, `[L]ater, (V)iew changes,
(A)ccept, (R)eject`, unless the agent's `review` is `"on-demand"`.

#### `:Agent review [{turn}]` {#:Agent-review}

Opens a tab page for each file the turn changed (the last turn with changes, without a number),
comparing the file in diff mode with its content from before the turn, named after the agent,
the session, and the turn: `[before codex #2 turn 3] src/args.rs`. Reviewing the same turn
again goes to its open tab page. Every diff command works: `do` and `dp` take or give back
single changes ([diff-mode](#)).

#### `:Agent accept [{turn}]` {#:Agent-accept}

Keeps the turn's changes, and forgets the content from before it. Without a number, every
turn's.

#### `:Agent reject [{turn}]` {#:Agent-reject}

Puts each file the turn changed back as it was before the turn, as one undo step, and saves
it; a file the turn created is deleted, with its buffers, also the one on this machine, and the
directories made for it stay.
A new file the turn could not save is only dropped. If a file changed after the agent wrote
it, or its buffer on this machine has unsaved changes ([agent-host-check](#)), guru asks
first: `[K]eep it, (R)estore`. When another agent's session wrote the file since, the question
names it:

```
src/args.rs changed after the agent wrote it in turn 3; codex #2 wrote it since.
Restore the version from before the turn anyway? [K]eep it, (R)estore:
```

A file that cannot be restored keeps its content from before the turn, so rejecting again
tries again.

## Agents {#config-agents} {#agent-presets}

guru knows these agents; the program must be installed, and signed in, in the container or on
the SSH host where the agent runs ([agent-hosts](#), [agent-install](#)). guru installs none of
them, and never starts one with a command that downloads it.

| Name | Command | Install | Sign in |
|------|---------|---------|---------|
| `antigravity` {#config-agents.antigravity} | `agy acp` | The Antigravity CLI | With `agy`, once |
| `claude` {#config-agents.claude} | `claude-agent-acp` | `npm install -g @agentclientprotocol/claude-agent-acp`, with Node.js 22 or newer | As the adapter's documentation says |
| `codex` {#config-agents.codex} | `codex-acp`, with `NO_BROWSER=1` | `npm install -g @agentclientprotocol/codex-acp @openai/codex` | `:Agent login` runs `codex login --device-auth`, which signs in to ChatGPT with a code; or an API key in `OPENAI_API_KEY` in its `environment` |
| `copilot` {#config-agents.copilot} | `copilot --acp --stdio` | `npm install -g @github/copilot`, with Node.js 22 or newer | `:Agent login` runs `copilot login --device-code`; or a fine-grained token with the "Copilot Requests" permission in `COPILOT_GITHUB_TOKEN` in its `environment` |
| `kimi` {#config-agents.kimi} | `kimi acp` | `npm install -g @moonshot-ai/kimi-code`, with Node.js 24.15 or newer; not the Python `kimi-cli`, which is archived | The sign-in it offers, in the terminal |
| `openrouter` {#config-agents.openrouter} | `claude-agent-acp`, with its models from OpenRouter | As `claude` | `api_key` in `[gateways.openrouter]` ([agent-openrouter](#)) |

Codex's sign-in with ChatGPT in a browser cannot finish in a container or on an SSH host, so
the preset hides it (`NO_BROWSER=1`); the sign-in with a code must be allowed in the ChatGPT
account's security settings, or by its workspace's administrator. Copilot's ACP server is a
preview of GitHub's, which may change; it needs a Copilot subscription, and each prompt uses a
premium request. Kimi's install script does not run on Alpine and other systems without glibc.
guru starts every agent in the mode in which it asks before it acts: a flag or variable that
lets an agent act without asking, which a table may add, gives up the questions of
[agent-permissions](#).

`[agents.<name>]` in the configuration file changes an agent, field by field, or adds one:

```toml
[agents.claude]
review = "on-demand"

[agents.mine]
command = "my-agent"
args = ["--acp"]
environment = { MY_AGENT_TOKEN = "..." }

# Codex under another name, with its own settings.
[agents.codex-review]
preset = "codex"
review = "always"
```

| Key | Contents |
|-----|----------|
| `preset` {#config-agents.preset} | The agent, from the table above, that this one starts from, under its own name: `preset = "codex"` in `[agents.codex-review]`. Without it, an agent with a preset's name starts from that preset, and another from nothing |
| `command` {#config-agents.command} | The program. A command whose file name (after the last `/`) is the preset's program, such as the same program under a full path, keeps the preset's install hint, `sign_in`, and the way it takes a gateway; another program loses them |
| `args` {#config-agents.args} | Its arguments |
| `environment` {#config-agents.environment} | A table of environment variables for it, named with letters, digits, and `_`, not starting with a digit. A preset's variables and a gateway's are kept, and the table's replace them one by one; a value may be the empty string, which the agent gets set and empty. guru passes nothing else of its own environment on to an agent: keys an agent needs go here, or where it runs. The values are never on a command line, where other users of the machine could read them: in a container they reach the agent through the container engine's environment, and on an SSH host through the standard input of the shell that starts it. |
| `sign_in` {#config-agents.sign_in} | The program, and its arguments, that signs you in to the agent, as a list: `["copilot", "login", "--device-code"]`. It runs in the terminal, where the agent runs ([agent-sign-in](#)); `sign_in = []` removes a preset's |
| `gateway` {#config-agents.gateway} | Where the agent's models come from: `"openrouter"` ([agent-openrouter](#)). Only an agent whose program guru can point at a gateway takes it: in this version, the Claude adapter's (`claude`, `openrouter`, and agents made from them) |
| `model` {#config-agents.model} | The model the agent asks its gateway for, such as `"~anthropic/claude-sonnet-latest"`, without control characters or spaces around it; only on an agent with a gateway, its own or its preset's |
| `review` {#config-agents.review} | `"always"` (the default): ask about a turn's changes when it ends; `"on-demand"`: only with `gr` or `:Agent review` |
| `confirm_commands` {#config-agents.confirm_commands} | Ask before each command (default `true`) |
| `allow_writes` {#config-agents.allow_writes} | Allow writes in the project for the whole session without asking (default `false`); writes outside the project and to `.git/`, `.guru/`, and `.devcontainer/` are always asked about |
| `message_limit_mib` {#config-agents.message_limit_mib} | The longest message guru reads from the agent, from 1 to 1024 (default 64); a longer one stops the agent |
| `request_timeout_ms` {#config-agents.request_timeout_ms} | How long a request other than a prompt waits for its answer, from 1 to 600000 (default 60000) |
| `output_limit_mib` {#config-agents.output_limit_mib} | The most output of a command that guru keeps, from 1 to 64 (default 1) |

A project's configuration cannot set `[agents]` or `[gateways]`: an agent's command runs with
your credentials, and a gateway's key is yours ([project-config](#)). `:Config reload` applies
`[agents]` and `[gateways]` to the sessions started after it; running sessions keep theirs.

When an agent does not start, the transcript says why: a program that is not installed is
named with how to install it, and an agent that exits shows the end of its error output.
`:Agent log` shows more.

## OpenRouter {#agent-openrouter} {#config-gateways}

OpenRouter serves many providers' models behind one account and key. It is not an agent: an
agent's program can take its models from it. Its key goes in one place, and each agent that
should use it says so:

```toml
[gateways.openrouter]
api_key = "sk-or-v1-..."

# The preset: the Claude adapter, with its models from OpenRouter. The model is optional.
[agents.openrouter]
model = "~anthropic/claude-sonnet-latest"

# Another agent through OpenRouter, under its own name.
[agents.claude-or]
preset = "claude"
gateway = "openrouter"
model = "~anthropic/claude-opus-latest"
```

| Key | Contents |
|-----|----------|
| `api_key` {#config-gateways.api_key} | The key of your OpenRouter account, without spaces or control characters. A configuration error about it is reported on its line and never shows it |

`gateway = "openrouter"` gives the agent the environment variables that point its program at
OpenRouter, with the key and the agent's `model`: for the Claude adapter,
`ANTHROPIC_BASE_URL=https://openrouter.ai/api`, the key in `ANTHROPIC_AUTH_TOKEN`, an empty
`ANTHROPIC_API_KEY`, and, with `model`, `ANTHROPIC_DEFAULT_OPUS_MODEL`,
`ANTHROPIC_DEFAULT_SONNET_MODEL`, and `ANTHROPIC_DEFAULT_HAIKU_MODEL`. Variables of the agent's
own `environment` replace them. The key reaches the agent as its other variables do, never on a
command line. An agent whose gateway has no key does not start:

```
guru: agent openrouter needs api_key in [gateways.openrouter]
```

OpenRouter says that the Claude adapter is made for Anthropic's models; another provider's
model through `model` is your choice. OpenRouter routes each request to one of the model's
providers: which providers may serve your account, and whether they may keep what is sent, is
set in OpenRouter's privacy settings. The agent sends your project's files to it, as it sends
them to its own provider otherwise.

Codex and Kimi take OpenRouter in their own configuration files, where the agent runs, not
through `gateway`. For Codex, `~/.codex/config.toml`, with the key in the agent's
`environment` (`[agents.codex] environment = { OPENROUTER_API_KEY = "..." }`):

```toml
model_provider = "openrouter"

[model_providers.openrouter]
name = "OpenRouter"
base_url = "https://openrouter.ai/api/v1"
env_key = "OPENROUTER_API_KEY"
```

Kimi Code takes another provider in its own `config.toml`, as its documentation shows; a
provider's `api_key_env` names the variable that holds the key, which the agent's
`environment` can set.

## Several agents in one project {#agent-several}

Sessions of different agents run at once, in one project or in several:
`:Agent new claude` and `:Agent new codex` in one tab page start two sessions, and the pane
shows the one started last. `:Agent show {name}` and `:Agent sessions` switch between them.

**Tab pages.** Each tab page's pane shows its own session, and `:Agent` commands act on the
session of the current tab page's pane, or of the transcript or prompt the cursor is in. Two
tab pages on one project, such as `:tabnew` and `:tcd` to it, can show Claude in one and Codex
in the other. A new tab page shows the session whose transcript or prompt its window holds, so
`CTRL-W T` in the pane keeps showing that session; another shows none until asked, and
`:Agent toggle` there opens the session shown last.

**What happens out of sight.** A session's header names the other sessions that wait for an
answer ([agent-pane](#)). Questions name their agent and session, and are asked wherever you
are. When a turn ends in a session the current tab page does not show, a message says so:
`codex #2 finished turn 3: :Agent show 2`. When a turn starts while another session's turn runs
in the same project (the same environment, and one project folder within the other), both
transcripts say so: `> guru: codex #2 is also working in this project`. Nothing is locked.

**One file, two agents.** An agent's change that is not saved yet belongs to its session, while
the buffer holds what that session wrote; once you edit the buffer, or undo, it is yours.

- A write of one session to a file that another session's save is writing waits for that save.
  If the save failed, the other session's change is still unsaved, and guru asks. So does a
  write you chose over unsaved changes while that save started, and a rejected turn's file,
  which is restored once the save ends.
- A write over unsaved changes that are not the writing session's own asks, and says whose they
  are: `Agent codex (session 2) wrote src/args.rs, which has unsaved changes of claude #1's.`
  `[T]heirs` keeps them, and the write fails. The same holds for the buffer on this machine of a
  file in a container's bind mount ([agent-host-check](#)).
- When a session writes a file that an open turn of another session changed, both transcripts
  say so, and rejecting the earlier turn asks before it restores the file, naming the later
  session ([:Agent-reject](#)).
- Review tab pages are named after the session and the turn ([:Agent-review](#)).

**Credentials.** Agents in one container run as one user, and can read each other's
credentials: the files their sign-ins keep in the home directory, such as `~/.codex/auth.json`
and `~/.copilot/config.json`, where Copilot keeps its token in plain text when there is no
keyring, and each other's environment, through `/proc`. An agent misled by what it reads could
send another's key away. Give each agent a key limited to what it needs, such as a
fine-grained GitHub token, or an OpenRouter key with a credit limit. An agent holds the keys
in its environment, a gateway's included, and the commands it runs itself get them too: a key
given to an agent is as safe as the agent.

## Installing agents in a devcontainer {#agent-install}

guru installs no agent. A project's devcontainer can carry several, in its
`devcontainer.json`:

```jsonc
{
  "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
  "features": { "ghcr.io/devcontainers/features/node:1": { "version": "24" } },
  "postCreateCommand": "npm install -g @agentclientprotocol/claude-agent-acp @agentclientprotocol/codex-acp @openai/codex @github/copilot @moonshot-ai/kimi-code"
}
```

Node.js 24 is new enough for each of them. Sign in to each agent once in the container
(`:Agent login`); its home directory keeps the credentials until the container is made again.
