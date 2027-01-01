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

#### `:Ag[ent] new [{name}]` {#:Agent} {#:Ag} {#:Agent-new}

Starts a session of agent `{name}`: of the same agent as the session shown, without a name,
or else `claude`. The agent runs in the tab page's working directory, the project root, and in
its environment, which must be an SSH host or a container ([remote-cwd](#)): in a local working
directory, guru shows an error and starts nothing ([agent-hosts](#)). The pane opens on the
right, two fifths of the screen wide (from 30 to 80 columns): the transcript above, the prompt
below, where the cursor goes. `<Leader>an` does the same. Names complete with `<Tab>`.

Each session is one process of the agent's. Sessions end when guru exits; their transcripts are
not kept.

#### `:Agent toggle` {#:Agent-toggle}

Closes the pane in the tab page, or opens it on the session shown last, or starts a session if
there is none. `:Agent` alone and `<Leader>aa` do the same.

#### `:Agent sessions` {#:Agent-sessions}

Picks a session to show, with the picker ([picker](#)).

#### `:Agent show {n}` {#:Agent-show}

Shows session `{n}` in the pane.

#### `:Agent stop` {#:Agent-stop}

Stops the agent's process and the commands it runs. The transcript stays.

#### `:Agent restart` {#:Agent-restart}

Starts the agent of the session again: after it stopped or exited, or, while it runs, after
stopping it. An agent that can load or resume a session continues the conversation; guru says
so in the transcript, and starts a new conversation when the agent cannot.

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

In a local working directory, `:Agent new`, `<Leader>an`, and `:Agent toggle` show an error
and start nothing:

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
number, the agent's mode, and the state, as in `claude #1 [code]: ready`. The state is `starting`, `signing in`, `ready`, `● working` while a
turn runs, `● waiting for you` while the agent waits for an answer, `failed`, or `ended`.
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
failed stays the agent's: rejecting the turn takes it back without asking. If the buffer has
unsaved changes of yours, or the file's buffer on this machine does ([agent-host-check](#)),
guru asks which to keep: `[Y]ours, (A)gent's`. Taking the agent's replaces yours as one undo
step, so `u` brings them back. Changes of yours saved before a
prompt (`(S)ave and send`) are formatted as `:w` formats them.

{#agent-commands} Commands run in the agent's environment, in the project root unless the
agent names another directory, without a shell. Their output shows in the transcript as it
comes; guru keeps the last `output_limit_mib` of it. When a command ends, guru checks the
project's buffers for changes it made to their files, as [:checktime](#) does, and the buffers
on this machine of files in a container's bind mounts ([agent-host-check](#)).

{#agent-sign-in} An agent that needs you to sign in says how: `[L]ater, 1 …, 2 …`. A method
that runs in the terminal hands the terminal to the agent's program until it ends, then the
session opens. On an SSH host, that program runs without the agent's `environment`, which
`ssh` could pass only on its command line, where every user of this machine can read it; set
those variables on the host.

## Reviewing changes {#agent-review}

guru keeps each file's content from before the first write of a turn, until you accept or
reject the turn. When a turn that wrote files ends, it asks, `[L]ater, (V)iew changes,
(A)ccept, (R)eject`, unless the agent's `review` is `"on-demand"`.

#### `:Agent review [{turn}]` {#:Agent-review}

Opens a tab page for each file the turn changed (the last turn with changes, without a number),
comparing the file in diff mode with its content from before the turn, `[before turn N]
{file}`. Every diff command works: `do` and `dp` take or give back single changes
([diff-mode](#)).

#### `:Agent accept [{turn}]` {#:Agent-accept}

Keeps the turn's changes, and forgets the content from before it. Without a number, every
turn's.

#### `:Agent reject [{turn}]` {#:Agent-reject}

Puts each file the turn changed back as it was before the turn, as one undo step, and saves
it; a file the turn created is deleted, with its buffers, also the one on this machine, and the
directories made for it stay.
A new file the turn could not save is only dropped. If a file changed after the agent wrote
it, or its buffer on this machine has unsaved changes ([agent-host-check](#)), guru asks
first: `[K]eep it, (R)estore`. A file that cannot be restored keeps its content
from before the turn, so rejecting again tries again.

## Agents {#config-agents} {#agent-presets}

guru knows these agents; the program must be installed, and signed in, in the container or on
the SSH host where the agent runs ([agent-hosts](#)).

| Name | Command | Install |
|------|---------|---------|
| `claude` {#config-agents.claude} | `claude-agent-acp` | `npm install -g @agentclientprotocol/claude-agent-acp`, with Node.js 22 or newer; sign in as its documentation says |
| `antigravity` {#config-agents.antigravity} | `agy acp` | The Antigravity CLI; sign in with it once |

`[agents.<name>]` in the configuration file changes an agent, field by field, or adds one:

```toml
[agents.claude]
review = "on-demand"

[agents.mine]
command = "my-agent"
args = ["--acp"]
environment = { MY_AGENT_TOKEN = "..." }
```

| Key | Contents |
|-----|----------|
| `command` {#config-agents.command} | The program |
| `args` {#config-agents.args} | Its arguments |
| `environment` {#config-agents.environment} | A table of environment variables for it, named with letters, digits, and `_`, not starting with a digit. guru passes nothing else of its own environment on to an agent: keys an agent needs go here, or where it runs. The values are never on a command line, where other users of the machine could read them: in a container they reach the agent through the container engine's environment, and on an SSH host through the standard input of the shell that starts it. |
| `review` {#config-agents.review} | `"always"` (the default): ask about a turn's changes when it ends; `"on-demand"`: only with `gr` or `:Agent review` |
| `confirm_commands` {#config-agents.confirm_commands} | Ask before each command (default `true`) |
| `allow_writes` {#config-agents.allow_writes} | Allow writes in the project for the whole session without asking (default `false`); writes outside the project and to `.git/`, `.guru/`, and `.devcontainer/` are always asked about |
| `message_limit_mib` {#config-agents.message_limit_mib} | The longest message guru reads from the agent, from 1 to 1024 (default 64); a longer one stops the agent |
| `request_timeout_ms` {#config-agents.request_timeout_ms} | How long a request other than a prompt waits for its answer, from 1 to 600000 (default 60000) |
| `output_limit_mib` {#config-agents.output_limit_mib} | The most output of a command that guru keeps, from 1 to 64 (default 1) |

A project's configuration cannot set `[agents]`: an agent's command runs with your
credentials ([project-config](#)). `:Config reload` applies `[agents]` to the sessions started
after it; running sessions keep theirs.

When an agent does not start, the transcript says why: a program that is not installed is
named with how to install it, and an agent that exits shows the end of its error output.
`:Agent log` shows more.
