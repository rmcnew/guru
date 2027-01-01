# Remote environments {#remote} {#remote.md}

guru edits files on other machines over SSH, and in containers, as if they were local: files
open, save, and reload there; the file tree and the picker list them; shell commands,
`:grep`, `:make`, Git, and language servers run there. Each place files can be is an
*environment*: the local machine, an SSH host, or a container.

## Remote names {#remote-names} {#ssh://} {#container://}

A file name that starts with `ssh://` or `container://` is remote:

| Name | Meaning |
|------|---------|
| `ssh://build-01/etc/hosts` | `/etc/hosts` on the host `build-01` |
| `ssh://alice@build-01:2222/srv/app` | The same, as user `alice`, on port 2222 |
| `ssh://[2001:db8::1]/tmp/x` | An IPv6 address goes in brackets |
| `ssh://build-01/~/notes.md` | `notes.md` in the home directory on `build-01` |
| `ssh://build-01` | The host's home directory |
| `container://web/app/main.py` | `/app/main.py` in the container `web` |
| `container://web` | The container's working directory |

The host is passed to `ssh`, so the aliases, users, ports, and jump hosts of `~/.ssh/config`
apply. A name with whitespace or a control character, or a host, user, or container name that
starts with `-`, is refused. Paths must be UTF-8; directory entries whose names are not are
left out of listings.

A path that starts with `/~` is relative to the home directory. To name a directory called
`~` at the root, write two slashes: `ssh://build-01//~`.

Remote names work wherever a file name does: on guru's command line, with `:edit`, `:split`,
`:write`, `:read`, `:cd`, `:badd`, the file tree, and `:Trust`. A name that needs the home or
working directory of a machine guru has not connected to yet waits: guru connects, then runs
the command. A name with an absolute path needs no connection to be named.

## The working directory {#remote-cwd}

`:cd ssh://build-01/srv/app` (also `:lcd` and `:tcd`) makes a remote directory the working
directory. Then, until it is changed:

- Relative names, absolute names, and `~/` names are in that environment: `:e src/main.rs`
  opens `/srv/app/src/main.rs` on `build-01`, `:e /etc/hosts` opens the host's `/etc/hosts`,
  and `~` is the remote home. `:cd` alone goes to the remote home.
- Shell commands (`:!`, filters, `:r !`, `:w !`), `:grep`, `:make`, and jobs run there, with
  `sh -c`: ['shell'](#) names a local program and is not used. `:shell` starts the user's login
  shell on the remote machine. `CTRL-C` stops the command there.
- The picker lists the files there, with `git ls-files` (in a trusted project), `rg --files`,
  or `find` ([picker-files](#)).

A local name needs a local working directory: `:cd ~` or `:cd /path` while the working
directory is local, or `:tcd` in another tab page.

The project configuration (`.guru/config.toml`) is read only from a local working directory.

## Connecting {#remote-connect}

#### `:Rem[ote] ssh {host}` {#:Remote} {#:Rem} {#:Remote-ssh}

Opens a tab page whose working directory is the home directory on `{host}`, which can be any
SSH name: `:Remote ssh alice@build-01:2222`. Hosts of `~/.ssh/config` complete with `<Tab>`, as
they do after `ssh://`.

#### `:Rem[ote]` {#:Remote-list}

Lists the remote environments guru has used and the state of each: connecting, connected,
disconnected, or failed, with why.

#### `:Rem[ote] reconnect [env]` {#:Remote-reconnect}

Closes the connection to `env` (by default that of the current buffer, or of the working
directory) and connects again at once, without waiting for the pause after a failure.

#### `:Rem[ote] disconnect [env]` {#:Remote-disconnect}

Closes the connection. Buffers keep their text, and the next operation connects again.

### SSH {#remote-ssh}

guru runs the system's `ssh` as a connection master, and sends every file operation and
command for that host through it, with SFTP for files: one login per host and session.

- **Host keys** are always checked (`StrictHostKeyChecking=yes`). A host whose key is not in
  `~/.ssh/known_hosts`, or whose key changed, fails with a message that says to connect with
  `ssh` once to check and accept its key. guru never accepts a key itself.
- **Authentication** uses keys and agents as `ssh` does. When `ssh` asks for a password, a
  passphrase, or a confirmation, guru asks on the command line, naming the host:
  `ssh://build-01: alice@build-01's password: `. What is typed for a password is not shown,
  not kept in the command-line history or a register, and cleared from memory once sent.
  `<Esc>` cancels. A notice from `ssh` (such as "touch your security key") shows as a
  message. Prompts wait until guru is in Normal mode with no other question asked. Keys typed
  at a prompt go to it, also while a file waits to be read over that connection; keys typed
  before it was shown wait for the file, and never reach the prompt.
  {#remote-askpass}
- **Lost connections** are reported in the status line (`ssh://build-01 [disconnected]`).
  Buffers keep their text; the next operation connects again, waiting a second after the
  first failure, then two, up to a minute. During that wait, operations on the host fail at
  once with the time left; `:Remote reconnect` tries at once.
- **Idle connections** close after `[remote] idle_disconnect_minutes` (default 30) without use,
  except while a window in any tab page shows one of the host's or container's files (a new
  file too) or a command runs there.
- guru stops its connection masters when it exits; after a crash, they end within a minute.
  Their sockets are in a private directory in `$XDG_RUNTIME_DIR/guru`, or else
  `$XDG_STATE_HOME/guru/run`. A socket's name carries the version of the options guru starts
  masters with, so a master started by an older guru, with other options, is never used.
- **Nothing is forwarded.** Every `ssh` guru runs turns off agent forwarding, X11
  forwarding, tunnels, and port forwardings (`ForwardAgent=no`, `ForwardX11=no`,
  `ForwardX11Trusted=no`, `Tunnel=no`, `ClearAllForwardings=yes`), whatever
  `~/.ssh/config` says: programs on the host, an agent among them, cannot use your SSH keys
  or reach this machine through guru's connection. A command run with `:!` on the host has no
  forwarded SSH agent either. {#remote-forwarding}
- Before an agent starts on a host, guru checks that the host is not this machine and does not
  share your home directory or guru's directories with it: it makes small private files there
  and asks the host to read them ([agent-host-check](#)). For agents, use an account of their
  own on the host, which holds only what they need.

### Containers {#remote-container}

guru drives the container engine's command-line program: `podman` by default, or `docker`
(`[container] engine`). The container must be running.

- **Files in bind mounts** are read and listed through their host paths, which is fast. When
  guru connects, it checks each mounted folder: the folder the container's first process sees
  must be the same folder as the mount's source on this machine. A mount that fails the check,
  such as one on another machine (an engine reached over the network, with `DOCKER_HOST` or
  `podman --remote`), one in a virtual machine, or one that guru is not allowed to look at (a
  rootful engine run by another user), is handled inside the container like other files. A
  file mounted on its own (`-v ./settings.toml:/app/settings.toml`) is handled inside the
  container too, and written in place, after a copy to the backup directory, because it cannot
  be replaced by renaming another file over it.
- guru opens files in a verified mount one directory at a time without following symbolic
  links; a path through a link is handled inside the container instead, so a link in the
  mounted folder cannot lead guru to a host file outside it. Writes, new folders, renames,
  and removals go through the host path only when the container's user is your own user on
  this machine (a rootless engine's root, or a rootful engine's root when you are root) and the
  file belongs to you; a replaced file keeps its group. Otherwise (for example a container user
  with another id) they happen inside the container, as its user, so owners and permissions
  stay right.
- **Other files** are handled inside the container with `sh`, `cat`, `ls`, `mkdir`, `mv`,
  `rm`, and `chmod`, which BusyBox provides too. They have no modification times, so guru
  notices changes made by others by comparing the contents' hashes. In an image without a
  shell (a "distroless" image), only files in verified bind mounts can be used, and other
  paths fail with a message that says so.
- **Commands** run with the engine's `exec`, as the devcontainer's `remoteUser` when the
  container has one, else the container's user. Once guru has connected, every command names
  the container by the id the engine reported, not by its name: a container removed and made
  again under the same name disconnects (`the container was removed or made again`), and the
  next operation connects to the new one and checks it again.

#### `:Cont[ainer] attach [name]` {#:Container} {#:Cont} {#:Container-attach}

Opens a tab page in the container's working directory. Without a name, lists the running
containers, or attaches to the only one. A devcontainer is shown with the folder it was made
for.

#### `:Cont[ainer] up [config]` {#:Container-up}

Starts the devcontainer of the local working directory with the Dev Containers CLI
(`devcontainer up --workspace-folder {dir} --docker-path {engine}`), and opens a tab page in
its workspace folder. `config` names a `devcontainer.json` other than the one the CLI finds.
The CLI's progress shows on the command line; if it fails, its log opens in a window. Without
the CLI, guru says how to install it (`npm install -g @devcontainers/cli`); containers started
another way can still be attached.

`:Container up` runs only in a trusted folder ([project-trust](#)), because the folder's
`devcontainer.json` decides what the CLI does on this machine: its `initializeCommand` runs
here, outside any container, and its `runArgs` and `mounts` can start the container
privileged or give it any of your files. In a folder not decided about, guru asks the trust
question first, and `:Container up` goes on if the answer is "Trust". In a folder marked
"Don't trust", or "Not now" in this session, it does not run; `:Trust` asks again.
guru can also find the configuration and offer to start it ([devcontainer-detect](#)).

#### `:Cont[ainer] detect` {#:Container-detect}

Looks for a devcontainer configuration at or above the working directory, as guru does at
startup, and asks whether to start it ([devcontainer-detect](#)). It asks whatever
`[container] detect` says, also with files named on the command line, inside a container, and
in a folder marked "Don't trust", because you asked; starting still needs a trusted folder.

| When | Message |
|------|---------|
| No configuration is found | `guru: no devcontainer configuration in {dir} or above` |
| The search failed | `guru: could not look for a devcontainer configuration: {reason}` |
| The working directory is remote | `guru: :Container detect looks in local folders` |
| The question, or a start from it, is already under way | `guru: the devcontainer question is already open` |
| `:Container up` runs, or waits for its trust question | `guru: :Container up is already running`, `guru: :Container up is waiting for the trust question` |

### Devcontainer detection {#devcontainer-detect}

When guru starts in a project that has a devcontainer configuration, it offers to start the
devcontainer and connect to it:

```text
/home/me/src/app has a devcontainer configuration: .devcontainer/devcontainer.json ("App")
[D]o nothing, (S)tart devcontainer:
```

| Key | Choice |
|-----|--------|
| `d`, `<Esc>`, `<CR>`, `CTRL-C` | Do nothing: the question closes, and guru does not offer again in this session. `:Container detect` still asks. |
| `s` | Start devcontainer |

**When guru offers.** Once per session, after the state file has been read, when all of these
hold:

- `[container] detect` is `"auto"` (the default) and guru was started with neither file names
  nor `+{command}` arguments, or it is `"always"`. Programs that start an editor name a file
  (`git commit`, `crontab -e`), and a question would interrupt them.
- guru does not run inside a container, or `detect` is `"always"`. guru is inside one when
  `/run/.containerenv` or `/.dockerenv` exists, or `container`, `REMOTE_CONTAINERS`, or
  `CODESPACES` is set.
- Neither the project's folder nor the working directory is marked "Don't trust".
- `+Container up` is not starting a devcontainer already.
- A configuration is found (see below).

The question waits until nothing else is going on: Normal mode, with no command under way
(such as a `:g` or `:normal` that waits); no other question, asked or waiting (recovery,
trust, and agent questions come first); no window drawn over the text (the picker, a popup,
the output); and no keys pending or waiting to run, so that it never takes a key meant for
something else. If you have typed or pasted anything since guru started, other than answers
to questions, guru does not ask; it says
`guru: {dir} has a devcontainer configuration; :Container detect offers to start it` instead,
once nothing else is going on, because `s` is also a Normal-mode command. Keys typed while
guru reads a file count, even if `CTRL-C` drops them. guru looks again only at startup and
with `:Container detect`, not after `:cd`.

**Where guru looks.** Starting at the working directory and going up, the first folder that
holds one of these is the project:

1. `.devcontainer/devcontainer.json`
2. `.devcontainer.json`
3. `.devcontainer/{folder}/devcontainer.json`, one level deep, by folder name: guru looks in
   the first 256 folders and keeps at most 32 configurations

Every configuration of that folder is offered. guru reads only `name` from each, and reads at
most 1 MiB; a file it cannot read as JSON with comments is still offered, without a name, and
the CLI reports its errors. A configuration whose real path (through symbolic links) is outside
the project is skipped unread, and so is anything that is not a regular file. A loop of
symbolic links is an error, which `:Container detect` shows.

A configuration can run commands on this machine once its folder is trusted, so guru looks
only in your own folders: it goes up only through folders you own that not everyone may write,
and stops at the first other one, at your home directory, and at `/`. Your home directory and
`/` are never a project, nor is `/tmp` or another folder anyone may write, nor a folder of
another user or anything above it. `:Container up` in such a folder still starts its
devcontainer, once you trust the folder.

**Start devcontainer.**

1. With several configurations, the picker lists them ("Devcontainer configurations").
   `<Esc>` returns to the question; `<C-q>` is refused (`guru: these results are not places
   in files`).
2. Starting needs a trusted folder ([project-trust](#)), because the Dev Containers CLI runs
   the configuration's `initializeCommand` on this machine every time it starts the container,
   even one that exists, and the configuration can start the container privileged or give it
   any of your files. In a folder not decided about, guru asks the trust question first; if the
   answer is not "Trust", or the folder is marked "Don't trust" or "Not now", the question
   returns with the note `Starting the devcontainer needs a trusted folder (:Trust {folder}
   asks again).` It names the folder whose decision holds the start back: the project's, one
   above it, or the folder you started guru in, by its real name or by the name you gave it,
   which may go through a symbolic link. `:Trust` without a folder asks about the project's folder, also
   from a folder below it.
3. guru runs `devcontainer up --workspace-folder {project} --docker-path {engine} --config
   {file}`, as `:Container up` does. The CLI looks for the container it made for this folder
   and configuration, by the labels it puts on its containers, running or stopped (VS Code
   uses the same labels), starts it if it is stopped, and makes one only when there is none.
   So starting again connects to the same container, and two configurations of one folder
   give two containers. Anyone who can run containers as you can make a container with those
   labels; they could also act as you directly.
4. guru opens the container's workspace folder, at the folder you started guru in below the
   project, or at the workspace folder if that folder is not in the container. It opens in
   the startup tab page if that still shows only an empty window, with no directory of its
   own (`:tcd`, `:lcd`), else in a new tab page.
5. If the CLI fails, its log opens in a window with `guru: :Container up failed: {reason}`
   and `:Container detect offers again`.

To connect to a running container the CLI did not make, such as one of a folder you do not
trust, use `:Container attach {name}`: it runs nothing of the project on this machine.

## Changes made by others {#remote-changes}

Remote files are not watched. Every `[remote] poll_interval_seconds` (default 15), guru checks
the remote files shown in the windows of the current tab page, and asks or reloads as it does
for local files ([timestamp](#)). `:checktime` checks at once.

## Limits {#remote-limits}

- Crash-recovery data for remote files is kept on the local machine, under the same rules as
  for local files ([recovery](#)).
- `CTRL-C` stops a remote command by its process id there; a program that ignores the signal
  keeps running until the connection closes.
- An SSH host's account needs a POSIX login shell (`sh`, `bash`, `dash`, `ksh`, `zsh`):
  `ssh` hands the command, quoted for such a shell, to the account's login shell. With
  `csh`, `tcsh`, `fish`, `nushell`, or Windows' `cmd.exe`, commands whose arguments hold
  quotes or other special characters fail. Containers run `sh` directly.
- Language servers run on the remote machine; guru finds them with the remote shell's
  `PATH`, as a program that the shell's `exec` can run (a shell builtin of the same name does
  not count). They are not told of file changes made outside guru.
- The `ssh://` and `container://` names are guru's own; `scp://` and other netrw names are
  not supported.

## Configuration {#config-remote} {#config-container}

```toml
[remote]
idle_disconnect_minutes = 30   # 0 keeps connections open
poll_interval_seconds = 15     # how often shown remote files are checked

[container]
engine = "docker"              # default: "podman"
devcontainer = "devcontainer"  # the Dev Containers CLI
detect = "auto"                # "auto": offer at startup without file or +command arguments,
                               # outside a container; "always": at every startup; or "never"
```

| Key | Contents |
|-----|----------|
| `[remote] idle_disconnect_minutes` {#config-remote.idle_disconnect_minutes} | Minutes after which an idle connection closes; 0 keeps connections open (default 30) |
| `[remote] poll_interval_seconds` {#config-remote.poll_interval_seconds} | How often remote files that are shown are checked for changes made by others (default 15) |
| `[container] engine` {#config-container.engine} | The container engine's program, Podman's or Docker's (default `podman`) |
| `[container] devcontainer` {#config-container.devcontainer} | The Dev Containers CLI's program, for `:Container up` (default `devcontainer`) |
| `[container] detect` {#config-container.detect} | When guru offers to start the working directory's devcontainer ([devcontainer-detect](#)): `"auto"`, at startup without file or `+{command}` arguments and outside a container; `"always"`, at every startup, also inside a container; or `"never"`, only with `:Container detect` (default `"auto"`) |

A project's configuration cannot set `[remote]` or `[container]`.
