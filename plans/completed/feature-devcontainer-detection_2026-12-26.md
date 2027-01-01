# guru: Devcontainer Detection Plan

| | |
|---|---|
| **Status** | Built: phases P1 to P4 (2026-12-31), corrected after the code review (2027-01-01). The design as built is in the [design note](../designs/devcontainer-detection_2026-12-31.md) |
| **Date** | 2026-12-26, revised 2026-12-27, 2026-12-31, and 2027-01-01 |
| **Feature** | Offer to start a project's devcontainer, or reuse the one that exists, and connect to it when guru opens the project |
| **Builds on** | Design §10.4 and §17.1 of the [initial design](../designs/completed/initial_design_2026-12-13.md); plan M7.4 and M7.5 of the [implementation plan](completed/implementation_plan_2026-12-16.md) |
| **Related documents** | [AGENTS.md](../AGENTS.md), [rust-instructions.md](../rust-instructions.md), [security review](../designs/completed/security_review_2026-12-25.md), [design note](../designs/devcontainer-detection_2026-12-31.md) |

This plan adds automatic detection of devcontainer configurations. It describes what the user
sees, how the work divides between the editor core and the services, the new types and
messages, the security rules, and the tests. It then splits the work into phases that can each
be reviewed as one pull request. The maintainer settled the decisions and approved the public
items on 2026-12-27 ([§11](#11-decisions)). A review of the plan the same day found ten
problems; [§15](#15-review-of-2026-12-27) lists each one and where the plan now addresses it.
The maintainer approved the changes it led to the same day, so phase P1 can start.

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
15. [Review of 2026-12-27](#15-review-of-2026-12-27)
16. [Revision History](#16-revision-history)

---

## 1. Summary

When guru starts in a folder that has a devcontainer configuration, or in a folder below one, it
asks a one-key question:

```text
/home/me/src/app has a devcontainer configuration: .devcontainer/devcontainer.json ("Rust")
[D]o nothing, (S)tart devcontainer:
```

- **`s`** (Start devcontainer) runs the Dev Containers CLI on the configuration, as
  `:Container up` does, and opens the project inside the container. The CLI reuses the
  project's container when one exists, running or stopped, and creates one otherwise.
- **`d`** (Do nothing), `<Esc>`, `<CR>`, or `CTRL-C` closes the question.

The request named a third choice, "Connect to existing devcontainer". The CLI already connects
to an existing container when its labels name the project's folder and configuration, so
"Start devcontainer" covers both cases ([§5.4](#54-what-the-cli-does), decisions D2 and D3).
`:Container attach {name}` still connects to any running container, without running the CLI.

The question appears only when nothing else is going on: it never takes keys typed for a picker,
an operator, or a mapping, and once the user has started typing it becomes a message instead
([§5.6.1](#561-when-the-question-can-be-shown)). Discovery never offers a configuration that
another user could have placed ([§5.2.2](#522-which-directories-are-searched)).

The feature reuses what M7 built: the trust rule and the CLI run of `:Container up`, its log
and result, the container environment, and the picker. It adds three things:

- discovery of configurations, in the file service;
- reading a configuration's name, as a pure function in a new module `core::devcontainer`;
- the question and its flow, in the editor (`core/editor/devcontainer.rs`).

---

## 2. Requirements

### 2.1 From the request

Revised on 2026-12-27, when the maintainer settled D2 and D3. The IDs are kept.

| ID | Requirement |
|----|-------------|
| R1 | Detect automatically when an opened project has a devcontainer configuration. |
| R2 | Offer two choices: "Start devcontainer" and "Do nothing". *(Revised: the request's three choices included "Connect to existing devcontainer", which R4 now covers.)* |
| R3 | "Start devcontainer" starts the project's devcontainer from the configuration and connects to it. |
| R4 | An existing devcontainer of the project is used rather than a new one: when a container's labels name the project's folder and configuration, "Start devcontainer" connects to it, starting it first if it is stopped. *(Revised: the request listed running containers of the same image to pick from.)* |
| R5 | *(Withdrawn: with a single "Start" choice there is no list of running containers that can be empty, so there is nothing to report before returning to the choices.)* |
| R6 | "Do nothing" closes the question. |

### 2.2 From AGENTS.md, the design, and the review

| ID | Requirement |
|----|-------------|
| R7 | Nothing from an untrusted project runs on this machine: starting a devcontainer needs a trusted folder (design §10.4, review M7 M-2). |
| R8 | The UI never blocks: discovery and starting run in services and answer with messages (AGENTS §9), and a service that cannot take the request still answers. |
| R9 | Every parser of outside input gets a fuzz target (AGENTS §13): `devcontainer.json`. |
| R10 | Only local projects, as for `:Container up` (design §10.4). |
| R11 | The question never takes a key typed for something else. |
| R12 | Discovery offers only configurations in the user's own directories: never in a directory of another user, in one anyone can write, in the home directory, or at `/`, and never a file that leads outside the project root. |

### 2.3 Not in scope

- Devcontainers of projects on SSH hosts.
- Reopening files that are already open locally inside the container.
- Listing running containers to pick from: `:Container attach` does that today.
- Stopping, removing, or rebuilding containers: guru never passes
  `--remove-existing-container`.
- Remembering the answer between sessions (see [Q1](#12-open-questions-and-later-work)).

---

## 3. What Exists Today

| Piece | Where | What the feature uses |
|-------|-------|-----------------------|
| `:Container up [config]` | [`core/editor/remote.rs`](../src/core/editor/remote.rs): `container_up`, `start_container_up`, `container_up_done` | The trust gate (`trust_of`, `ask_trust`, `container_up_waiting`, `container_up_trust_answered`), the log on the command line, and the tab page opened at `container://{name}{remoteWorkspaceFolder}`, or `container://{name}` when the workspace is missing or not absolute. `container_up` refuses a second run while `container_log` or `container_up_waiting` is set |
| `devcontainer up` | [`app/remote.rs`](../src/app/remote.rs): `ContainerUpRun`, `parse_up` | Runs `devcontainer up --workspace-folder <dir> --docker-path <engine> [--config <file>]`, streams bounded log lines, reads the JSON result, and names the container through `inspect` |
| `:Container attach` | `RemoteCommand::ListContainers`, `list_containers`, `parse_ps` | Unchanged. It connects to a running container by name and runs nothing of the project on this machine |
| Container environment | [`env/container.rs`](../src/env/container.rs) | Connecting once the container runs, with mount verification (unchanged) |
| One-key questions | [`core/editor/files.rs`](../src/core/editor/files.rs): `Prompt`, `PromptChoice`, `PromptPurpose`, `prompt_key` | Vim's `confirm()` dialog. The first choice is the default, and `<Esc>`, `<CR>`, and `CTRL-C` pick it. Keys that name no choice are ignored. The message may span lines. `process_key` gives keys to an open prompt before the picker |
| Project trust | [`core/editor/trust.rs`](../src/core/editor/trust.rs) | The question queue, `container_up_question` (an extra line in the trust question), and `project_pending`. The trust question names `.guru/config.toml` when the project configuration's root equals the root asked about |
| Startup hook | `Editor::trust_state_loaded` sends `Effect::FindProjectConfig` once the state file is read, also with `--clean` | The point at which discovery starts |
| Dispatch | [`app/dispatch.rs`](../src/app/dispatch.rs) | `Effect::FindProjectConfig` sends no answer when the file service's queue is full, so `project_pending` stays set; `ReadApprovedConfig` shows the pattern to follow, an answer with an error |
| Project configuration search | [`config/project.rs`](../src/config/project.rs): `find_project` | The pattern for walking up from the working directory through an `EnvHandle` |
| Pickers fed by the core | [`core/editor/picker.rs`](../src/core/editor/picker.rs): `open_items_picker`, `close_picker`, `pick`, `export_picker`; `PickerSource::AgentSessions`, `PickTarget::CodeAction` | The list of configurations. `pick` closes the picker before it acts on the target. `export_picker` (`<C-q>`) refuses only the command and help lists |
| Remote tab pages | `open_env_tab`, `Pending::Tab`; `directory_checked` ([`core/editor/wincmd.rs`](../src/core/editor/wincmd.rs)) | Opening a tab page at a container location once it has connected. A tab directory that does not exist is taken back, and the tab page falls back to the global, local, directory |
| Waiting for a free command line | `next_askpass`, and the calls at the end of `Editor::handle` ([`core/editor/mod.rs`](../src/core/editor/mod.rs)); `ready_for_check` (which includes `pending_keys`, `waits_for_mapping`, and `in_frame`), the typeahead, `holds_input`, `startup_commands` | When to show the question. `next_askpass` lets an open picker through on purpose, so its gate is not enough here |
| File metadata | `FileStat` ([`env/mod.rs`](../src/env/mod.rs)) | The permission bits (`mode`); it has no owner yet |
| Display of outside text | `make_visible` ([`core/text/display.rs`](../src/core/text/display.rs)); `unicode-segmentation` | Showing control characters visibly, and cutting at grapheme clusters |
| `[container]` | [`config/mod.rs`](../src/config/mod.rs): `parse_container`; project files may not set it ([`config/project.rs`](../src/config/project.rs)) | Where the new setting goes, kept out of project files (G21) |
| Test helpers | A fake `devcontainer` script (tests in `app/remote.rs`); `fake_engine` and `fake_engine_inspecting` (`env/container.rs`); `Guru::start_with_path` ([`tests/pty.rs`](../tests/pty.rs)), which starts guru in its temporary home; real Podman and CLI tests in [`tests/remote.rs`](../tests/remote.rs), ignored by default | The service, end-to-end, and real-program tests |

---

## 4. User Experience

### 4.1 When guru offers

guru offers automatically, once per session, when all of these hold:

1. `[container] detect` is `"auto"` (the default) and guru started with neither file arguments
   nor `+{command}` arguments, or it is `"always"` ([§4.6](#46-configuration), D9).
2. guru does not run inside a container ([§5.2.4](#524-inside-a-container)), or `detect` is
   `"always"`. In this repository's own devcontainer, for example, an automatic offer would be
   noise.
3. Neither the project root nor the working directory is marked "Don't trust" (D4). Both are
   checked, because a decision may have been saved under a name that goes through a symbolic
   link.
4. A configuration is found at or above the working directory, under the rules of
   [§5.2](#52-discovery).

**When it is looked for.** Discovery starts when the state file has been read, next to the
search for the project configuration (`trust_state_loaded`). Trust decisions are known then.

**When it is shown.** Only when nothing else is going on: Normal mode with no view open, no keys
pending, and no other question waiting ([§5.6.1](#561-when-the-question-can-be-shown)). Recovery
questions (E325) and the trust question come first.

**When the user has started typing.** If a key has been typed outside a question since guru
started, the automatic offer is not asked. guru shows a message instead:
`guru: {root} has a devcontainer configuration; :Container detect offers to start it`. A key
that names a choice, such as `s`, is also a Normal-mode command, and a question that appears
while the user types would take it. Keys that answer the recovery or trust questions do not
count.

**Why not when files or commands are named.** Programs start an editor in the project folder
with a file to edit. `git commit` passes `.git/COMMIT_EDITMSG`, and `git rebase -i`,
`crontab -e`, and `sudoedit` do the same. `+{command}` arguments also name a task. A question
there would interrupt it. `:Container detect` offers on demand
([§4.5](#45-container-detect)).

**Why not after `:cd`.** guru reads the project configuration only at startup, and detection
follows the same rule. `:Container detect` covers a change of folder (see
[Q2](#12-open-questions-and-later-work)).

### 4.2 The question

```text
{root} has a devcontainer configuration: {file} ("{name}")
[D]o nothing, (S)tart devcontainer:
```

| Key | Choice | Action |
|-----|--------|--------|
| `d`, `<Esc>`, `<CR>`, `CTRL-C` | Do nothing | Closes the question ([§4.4](#44-do-nothing)) |
| `s` | Start devcontainer | [§4.3](#43-start-devcontainer) |

"Do nothing" comes first because a guru prompt's first choice is its default: `<Esc>` and `<CR>`
must never start a container. The trust question puts "Not now" first for the same reason (D1).

The first line varies:

- One configuration: `{file}` is its path relative to `{root}`, followed by `("{name}")` when
  `devcontainer.json` has a `name`. The name is cut at 60 grapheme clusters.
- Several configurations: `{root} has {n} devcontainer configurations: {name or folder}, ...`,
  in discovery order.
- When the question returns because the folder is not trusted
  ([§4.3](#43-start-devcontainer), step 2), the note
  `Starting the devcontainer needs a trusted folder (:Trust {folder} asks again).` comes
  first, on a line of its own. `{folder}` is the folder whose decision holds the start back:
  the root's, one above it, or the working directory's under either of its names (code review
  M-3). `:Trust` without an argument acts on the devcontainer project's root when the current
  file or working directory is in it.

The prompt's message may span lines, so every part that comes from outside guru (`{root}`,
`{file}`, `{name}`, and folder names) goes through `make_visible` before the message is put
together. A line break in a name is shown as `^J` and cannot add a line to the question.

### 4.3 Start devcontainer

1. **Configuration.** With several configurations, the picker opens with the title
   "Devcontainer configurations" and items `{name or folder} — {file}`. `<Esc>` returns to the
   question. `<C-q>` is refused with `guru: these results are not places in files`, as for the
   command list, so the quickfix list is kept.
2. **Trust** (R7). guru looks up the decision for the project root and for the working
   directory:
   - "Don't trust", or "Not now" this session, for either: guru returns to the question with
     the note. A "Don't trust" folder is only reachable through `:Container detect`.
   - The root trusted: guru goes on.
   - Otherwise guru asks the trust question about the root, with the line that
     `:Container up` adds, worded for this path: "Starting the devcontainer would run the Dev
     Containers CLI in {root}: its devcontainer.json can run commands on this machine
     (initializeCommand) and give the container any of its files." "Trust" goes on. "Not now"
     and "Don't trust" return to the question with the trusted-folder note.
   - Trust is needed even when the container already exists, because the CLI runs
     `initializeCommand` on this machine on every start ([§5.4](#54-what-the-cli-does)). To
     connect to a running container of an untrusted folder, `:Container attach {name}` runs
     nothing of the project here.
3. **Start.** guru runs `devcontainer up --workspace-folder {root} --docker-path {engine}
   --config {file}` through the existing `ContainerUpRun`. `--config` is always passed, so the
   configuration chosen is the one started. The CLI reuses the container it made earlier for
   this folder and configuration, running or stopped, or creates one (D2, D3). The log's last
   line shows on the command line (`Container up: …`), as today. If a `:Container up` runs or
   waits for its trust question, the start is refused with that command's message, and the
   question returns; the question is not shown while one runs, so this is only a safeguard.
4. **Connect.** On success, guru opens `container://{name}{remoteWorkspaceFolder}/{subdir}`,
   where `{subdir}` is the working directory relative to `{root}`
   ([§5.5](#55-where-the-connection-opens)). Starting can take minutes, so whether the current
   tab page can be reused is decided when the start ends (D5). It is reused only if it has a
   single window (no split, file tree, or agent pane) showing an unnamed, empty, unmodified
   buffer with no undo history. Otherwise a new tab page opens, as for `:Container up`, so that
   nothing the user did during the start is displaced. guru shows the location.
5. **Failure.** The output window shows the log and `guru: :Container up failed: {reason}`,
   as today, plus `:Container detect offers again`. The question does not return, because the
   log needs the screen.

### 4.4 Do nothing

`d`, `<Esc>`, `<CR>`, and `CTRL-C` close the question and nothing else happens. guru makes no
further automatic offer for this project in this session. `:Container detect` still asks.

### 4.5 `:Container detect`

`:Container detect` is a new subcommand (D6). It looks for a configuration from the current
window's working directory and asks the question. It ignores `[container] detect`, file and
`+{command}` arguments, running inside a container, keys typed earlier, and a "Don't trust"
decision, because the user asked. The rules of [§5.2](#52-discovery) still apply.

| Situation | Message |
|-----------|---------|
| No configuration found | `guru: no devcontainer configuration in {dir} or above` |
| Discovery failed | `guru: could not look for a devcontainer configuration: {reason}` |
| The working directory is remote | `guru: :Container detect looks in local folders` |
| The question or a start is already running | `guru: the devcontainer question is already open` |
| `:Container up` runs or waits for trust | that command's messages: `guru: :Container up is already running`, `guru: :Container up is waiting for the trust question` |

`:Container` completion gains `detect` (`cmdcomplete.rs`, next to `attach` and `up`).

### 4.6 Configuration

```toml
[container]
detect = "auto"   # "auto": at startup without file or +command arguments, outside a container;
                  # "always": at every startup, also inside a container; or "never"
```

`[container] detect` is read only from the user's configuration: project files may not set
`[container]` (G21). An invalid value is reported with file, line, and key path, and the
default applies, as for every key.

### 4.7 Messages

| When | Kind | Text |
|------|------|------|
| The offer is ready but the user has typed | info | `guru: {root} has a devcontainer configuration; :Container detect offers to start it` |
| Start begins | info | `guru: starting the devcontainer of {root}` (today's message) |
| Connected | info | the location, as `open_env_tab` shows it |
| Start failed | error, output window | today's log and error, plus `:Container detect offers again` |

---

## 5. Design

### 5.1 Overview

```text
 Editor core                          File service               Remote service
 -----------                          ------------               --------------
 StateLoaded -> trust_state_loaded
   Effect::FindDevcontainer{dir} ---> find_devcontainer(env, dir, home, uid)
   <--- ServiceMessage::DevcontainerFound{dir, result}
        (or, if the file service's queue is full, the same message with an error,
         sent by the app at once)
 the question (Prompt), once the editor is idle (§5.6.1)
   s: RemoteCommand::ContainerUp{workspace, config} ---------> devcontainer up (as today)
   <--------------------------- ContainerUpLog, ContainerUpDone (as today)
   open_env_tab(container://name/path) -> Connect (as today)
```

The core keeps the flow and does the pure work: reading a configuration's name and computing
where the connection opens. The services do the I/O: reading files, canonicalizing paths,
checking owners, and running the CLI. This keeps the layer rules in `tests/layering.rs` intact.

### 5.2 Discovery

#### 5.2.1 Where configurations are looked for

The project root is the nearest directory, starting at the working directory and walking up,
that holds at least one of these, in the order of the Dev Container specification:

1. `.devcontainer/devcontainer.json`
2. `.devcontainer.json`
3. `.devcontainer/<folder>/devcontainer.json`, one level deep, folders sorted by name

The first two are the files the CLI finds by itself. The others need `--config`, which guru
always passes. Every configuration of the nearest root is collected.

The code goes in a new `src/files/devcontainer.rs`, `find_devcontainer(env, start, home, uid)`,
reached through a new `FileRequest::FindDevcontainer` in `files/service.rs`. `uid` is the
user's effective ID, which the app reads once with `rustix::process::geteuid`. Like
`FindProjectConfig`, discovery uses the local environment's `EnvHandle` (`stat`,
`canonicalize`, `read_dir`, `read_to_end`), so tests run it over `MemoryEnv`.

**Canonical names.** `find_devcontainer` first canonicalizes `start` and `home`, and walks up
from the canonical start. So the root, the configuration paths, and the start it reports are
all canonical, and `covers(root, start)` holds by construction. This matters for `home`, which
can itself be a symbolic link (`/home` to `/var/home` on some systems), and because the CLI
labels the container with the paths it is given ([§5.4](#54-what-the-cli-does)). guru's
working directory is usually canonical already: `getcwd` gives it at startup, and `:cd` takes
the canonical name once the directory is checked.

#### 5.2.2 Which directories are searched

A devcontainer configuration can run commands on this machine once trusted, so discovery only
offers one from the user's own directories (R12). Like Git's ownership check, the walk examines
a directory only if:

- the user owns it (its owner is `uid`), and
- not everyone may write it (`mode & 0o002 == 0`).

The walk stops, without examining it, at the first directory that fails either rule, at the
home directory, and at `/`. So these are never a devcontainer root (D7, D10):

- `/`, and the home directory itself, even when guru starts there: a configuration there would
  give a container the whole home directory;
- `/tmp`, `/var/tmp`, `/dev/shm`, and any other directory everyone can write, where another
  user could plant `.devcontainer.json`;
- a directory of another user, and anything above it.

If guru runs as root, root's directories are its own. The owner comes from a new field,
`FileStat::owner` ([§5.7](#57-types-and-messages)); a directory whose owner is unknown counts
as another user's.

#### 5.2.3 Candidates, limits, and failures

- **Links.** Each candidate is canonicalized before it is read. A candidate whose canonical path
  is outside the canonical root is skipped with a log entry and never read, so a link in an
  untrusted project cannot show part of another file or point the CLI at a configuration
  elsewhere. This covers a `.devcontainer` folder that is itself a link.
- **Not a file.** A candidate that is missing, a directory (`IsADirectory`), or not a regular
  file (a pipe or device, `InvalidInput`) is skipped, and discovery goes on.
- **Too large.** Each file is read up to 1 MiB, the configuration limit (`MAX_CONFIG_BYTES`).
  A larger file is still a configuration, without a name, with a log entry: the CLI reads it
  and reports its own errors. guru never reads past the limit.
- **Not readable as JSON.** A file that is not UTF-8 or not valid JSON with comments is still a
  configuration, without a name, for the same reason.
- **Subfolders.** At most 32 subfolder configurations are collected, from at most the first 256
  subfolders examined, with a configuration or without (code review M-2); the rest are
  ignored, with a log entry. A folder whose name is not a valid `EnvPath` is skipped.
- **Other errors.** Any other error (permission denied, a loop of links) ends the search. The
  answer carries the error, which `:Container detect` shows and the automatic offer only logs.

#### 5.2.4 Inside a container

At startup, before the event loop, the app checks:

- whether `/run/.containerenv` (Podman) or `/.dockerenv` (Docker) exists;
- whether `container`, `REMOTE_CONTAINERS`, or `CODESPACES` is set, through the injected
  `EnvLookup`.

The file check is a function the caller passes in (`Fn(&Path) -> bool`, `tokio::fs::try_exists`
in the app), so unit tests choose its answer. An error, such as permission denied, counts as
"does not exist". If any check holds, the app sets `EditorConfig::in_container`, which turns off
the automatic offer for `"auto"` only.

### 5.3 Reading `devcontainer.json`

guru reads one key, `name`, to show in the question and the configuration list. Everything else
in the file is the CLI's business.

`devcontainer.json` is JSON with comments, and it allows trailing commas. `core::devcontainer`
reads it in two steps (D8):

1. A leading byte-order mark is dropped, as guru drops it when it loads a file, so columns on
   the first line are those guru shows. A small pure function then replaces `//` and `/* */`
   comments outside strings, and trailing commas, with spaces. A trailing comma follows a
   value and comes before `]` or `}`; a comma after `{`, `[`, `:`, or another comma stays, so
   `{,}` is an error. A `//` comment ends at a line feed or a carriage return, as in the CLI's
   parser. Line breaks inside comments stay where they are. So tokens on either side of a
   comment never join (`1/*x*/2` stays two numbers, and an error), and `serde_json`'s line and
   column numbers stay those of the file.
2. `serde_json` parses the result, and a top-level string `name` is kept without the
   whitespace around it, cut at 60 grapheme clusters (`unicode-segmentation`). A blank name is
   no name. The other values, a `name` that is not a string included, are skipped without
   being stored, and without recursion however deep they are. `serde_json` converts a number
   before guru sees its type, so a `name` that is a number too large for a 64-bit float is a
   syntax error; the configuration is shown without a name either way.

`parse_config_name(text)` returns `Result<Option<String>, DevcontainerParseError>`. The file
service logs an error and keeps the configuration without a name. The function is about 100
lines with no new dependency, and it gets a fuzz target.

### 5.4 What the CLI does

guru relies on the Dev Containers CLI's own rule for finding a project's container (D2, D3).
Checked against version 0.92.0, the version pinned in CI (`DEVCONTAINERS_CLI_VERSION`):

- `devcontainer up` looks for a container, running or stopped (`ps -a`), labelled
  `devcontainer.local_folder={root}` and `devcontainer.config_file={file}`. Containers made by
  older versions that carry only the folder label are also found.
- If it finds one, it reuses it, starting it if it is stopped. Otherwise it creates one from the
  configuration, building the image first if needed, and sets both labels on it, so that the
  next start finds it.
- VS Code labels its containers in the same way, so guru and VS Code share one container per
  folder and configuration. Two configurations of one folder give two containers.
- It runs the configuration's `initializeCommand` on this machine every time, before it looks
  for the container, so starting needs a trusted folder even when the container exists
  ([§4.3](#43-start-devcontainer), step 2).

guru passes neither `--remove-existing-container` nor `--id-label`, so this rule applies as is.
The real-program tests of P4 pin it ([§8](#8-phases)).

### 5.5 Where the connection opens

- guru opens the CLI's `remoteWorkspaceFolder`, which is where `{root}` appears in the
  container, plus `{subdir}`, the working directory relative to the root. A relative path that
  would leave the root is dropped.
- When `remoteWorkspaceFolder` is missing, or not an absolute `EnvPath` (relative, empty, or
  holding a NUL byte), guru opens `container://{name}`, the container's default directory, as
  `container_up_done` does today, rather than failing after the container has started.
- A configuration can mount the project so that `{subdir}` is not in the container (a custom
  `workspaceMount`). `directory_checked` would then take the tab page's directory back to the
  local one. So the flow remembers the location it opened and the workspace folder. When
  `directory_checked` reports that location missing, the tab page's directory becomes
  `container://{name}{remoteWorkspaceFolder}` instead.

The pure function `core::devcontainer::workspace_in_container(remote_folder, root, start)`
computes the location, and `container_up_done` uses it.

### 5.6 The question's flow

`core/editor/devcontainer.rs` holds `DevcontainerOffer` in the `Editor`. It has these fields:

- `state`, the step the flow is in;
- `project`, the `DevcontainerProject` found;
- `origin`, `Auto` or `Command` (`:Container detect`);
- `shown`, whether the question has been asked in this flow;
- `typed`, whether a key has been typed outside a question since startup;
- `declined`, the roots answered "Do nothing" this session;
- `opened`, the location opened and its workspace folder, until `directory_checked` answers
  ([§5.5](#55-where-the-connection-opens)).

#### 5.6.1 When the question can be shown

`next_devcontainer_offer()` asks the question only when all of these hold. It is called at the
end of `Editor::handle`, after `next_trust_question()` and `next_askpass()`:

- Normal mode, with no prompt, input line, `:s` confirmation, output window, picker, or popup
  (completion, hover, signature) open, no insert session, and no `:g`, `:normal`, `:cdo`, or
  rest of a line under way (`ready_for_check`, code review M-1). Unlike `next_askpass`, the
  picker holds the question back, because `process_key` gives keys to a prompt before the
  picker.
- No keys pending: no partly typed command, count, or operator (`pending_keys`), no keys
  waiting for a longer mapping (`waits_for_mapping`), nothing in the typeahead (keys from a
  macro or repeat, and typed keys left when a slice of the typeahead ran out of time), and no
  input held back (`holds_input`: the clipboard, a shell command, startup, a file being read).
- No startup commands left to run (`startup_commands`).
- No askpass prompt shown or queued (`remote.askpass`, `remote.queued`).
- No `:Container up` running or waiting for its trust question (`remote.container_log`,
  `remote.container_up_waiting`).
- Startup is not waiting for remote environments.
- No trust question is queued, `:Trust` is not reading the approved copy of a changed project
  configuration, and the project configuration is no longer being looked for
  (`project_pending` is false).
- No agent question is waiting.

For the automatic offer (`origin` is `Auto`), before the question is first shown: if `typed` is
set, the flow ends with the message of [§4.1](#41-when-guru-offers) instead, once the same
conditions hold, so that the message does not replace another view's. `process_key` sets
`typed` for every key that does not go to a prompt, and `handle_key` for every key held while
input waits, even one an interrupt then drops; pastes count alike.

#### 5.6.2 States

| State | Event | Next state | Effects |
|-------|-------|------------|---------|
| Idle | State file read, conditions of §4.1 hold | Detecting | `Effect::FindDevcontainer` |
| Idle | `:Container detect`, no `:Container up` running or waiting | Detecting | `Effect::FindDevcontainer` |
| Detecting | `DevcontainerFound(Ok(None))` | Idle | message only for `:Container detect` |
| Detecting | `DevcontainerFound(Err)` | Idle | message for `:Container detect`; log entry otherwise |
| Detecting | `DevcontainerFound(Ok(Some))` | Offered | — |
| Offered | `Auto`, not `shown`, `typed` | Idle | the message of §4.1 |
| Offered | the question can be shown (§5.6.1) | Asking | `ask(Prompt, PromptPurpose::Devcontainer)`; `shown` set |
| Asking | `d`, `<Esc>`, `<CR>`, `CTRL-C` | Idle (root declined) | — |
| Asking | `s`, several configurations | ChoosingConfig { picker } | picker of configurations |
| Asking | `s`, one configuration | see "Start" below | |
| ChoosingConfig | the picker closes (with or without a pick) | Offered (no note) | — |
| Offered | `PickTarget::DevcontainerConfig(i)`, `i` in range | see "Start" below | |
| Start, `:Container up` running or waiting | — | Offered (that command's message) | — |
| Start, trusted | — | Starting | `RemoteCommand::ContainerUp` with `config` |
| Start, undecided | — | AwaitingTrust | `ask_trust` (sets `container_up_waiting`) |
| Start, refused | — | Offered (trust note) | — |
| AwaitingTrust | "Trust" | Starting | `RemoteCommand::ContainerUp` |
| AwaitingTrust | "Not now", "Don't trust" | Offered (trust note) | — |
| Starting | `ContainerUpDone(Ok)` | Idle | open the tab page (§4.3 step 4); set `opened` |
| Starting | `ContainerUpDone(Err)` | Idle | output window (§4.3 step 5) |
| any | `directory_checked` reports `opened` missing | unchanged | the tab page's directory becomes the workspace folder (§5.5) |

A `DevcontainerFound` that arrives in any state but Detecting, or for another directory, is
ignored.

**The picker's order.** `pick` closes the picker before it acts on the target, so
`devcontainer_picker_closed(id)` runs first and moves ChoosingConfig { picker: id } to Offered.
The `PickTarget::DevcontainerConfig(i)` that follows in the same key is then accepted in
Offered. Because the end of `Editor::handle` runs after both, the question is not shown again in
between. Only one picker is open at a time, so no older list can send a target.

How it joins the existing code:

- **Trust.** `container_up_waiting` and `container_up_trust_answered` gain an origin
  (`Command` or `Offer`). An answer that refuses returns an `Offer` to Offered instead of
  showing `:Container up`'s error. `container_up_question` words its line for each origin.
- **Starting.** `start_container_up` takes the configuration, and `container_up_done` takes the
  origin, which carries `{subdir}`. The tab page's reuse is decided in `container_up_done`.
- **Pickers.** `close_picker` calls a new `devcontainer_picker_closed(id)`, as it calls
  `lsp_symbols_closed`. `export_picker` refuses `PickerSource::DevcontainerConfigs`.
- **One run at a time.** `:Container up` already refuses while `container_log` or
  `container_up_waiting` is set, and the flow uses both, so it is refused while the flow starts
  or waits for trust. The flow checks the same two fields before it starts
  (§5.6.1 and the "Start" rows), and `:Container detect` is refused while the flow is not Idle.
- **Directories.** `directory_checked` tells the flow when the location in `opened` is missing.

### 5.7 Types and messages

The maintainer approved these items on 2026-12-27 (AGENTS §5.2). The review changed three of
them and added two, marked **(changed)** or **(new)**; the maintainer approved those the same
day.

```rust
// core::devcontainer (new, pure; no I/O). Fields are shown public for brevity; the
// implementation keeps them private behind methods where AGENTS §6.4 asks for it.
pub struct DevcontainerProject {
    pub root: EnvPath,                      // canonical; the folder that holds the configuration
    pub start: EnvPath,                     // canonical; where discovery began, under root
    pub configs: Vec<DevcontainerConfig>,   // never empty; each canonical and under root
}
pub struct DevcontainerConfig {
    pub path: EnvPath,
    pub name: Option<String>,               // at most 60 grapheme clusters
}
pub enum DetectMode { Auto, Always, Never }

#[derive(Debug, thiserror::Error)]
pub enum DevcontainerParseError { /* line and column of the JSON error */ }

pub fn parse_config_name(text: &str) -> Result<Option<String>, DevcontainerParseError>;
pub fn workspace_in_container(remote_folder: &EnvPath, root: &EnvPath, start: &EnvPath)
    -> Option<EnvPath>;
```

| Type | Change |
|------|--------|
| `core::devcontainer` | the items above; `parse_config_name` and `DevcontainerParseError` **(changed)**, replacing `config_name(text) -> Option<String>`, so that the error type is used and reaches the log |
| `core::event::Effect` | `FindDevcontainer { dir: EnvPath }` |
| `core::event::ServiceMessage` | `DevcontainerFound { dir: EnvPath, result: Result<Option<Box<DevcontainerProject>>, String> }` **(changed)**: an error is told apart from "none found" |
| `core::picker::PickerSource` | `DevcontainerConfigs` (not in `ALL`, like `AgentSessions`) |
| `core::picker::PickTarget` | `DevcontainerConfig(usize)` |
| `core::editor::files::PromptPurpose` | `Devcontainer` (crate-private) |
| `core::editor::EditorConfig` | `devcontainer_detect: DetectMode`, `in_container: bool` |
| `files::service::FileRequest` | `FindDevcontainer { dir }` |
| `config::RemoteConfig` | `detect: DetectMode`; `ContainerSection` gains `detect` |
| `env::FileStat` | `owner: Option<u32>` **(new)**: the owner's user ID where the environment reports one. The local environment always does; SSH hosts and containers report none for now |
| `testing::MemoryEnv` | `set_owner(path, uid)` **(new)**, for a path and everything under it; without it, files have no owner (test-util only) |
| `app` | the inside-container check (§5.2.4); `geteuid`; dispatch of `Effect::FindDevcontainer`, answering with an error when the file service's queue is full, and the same fix for `Effect::FindProjectConfig` (`ProjectConfigFound(None)`) |

`RemoteCommand::ContainerUp` already takes a configuration file, and `ContainerUpDone`,
`ContainerSummary`, and `:Container attach` are unchanged.

### 5.8 Contracts

- `DevcontainerProject::new`:
  - `#[requires(!configs.is_empty(), "a devcontainer project has a configuration")]`
  - ``#[requires(!has_parent_component(&root), "the project root has no `..` component")]``
  - `#[requires(within(&root, &start), "the start directory is inside the project root")]`
  - `#[requires(configs.iter().all(|c| within(&root, c.path())), "configurations are in root")]`
  - `within` is `covers` and no `..` component: `covers` compares bytes, so
    `/src/app/.devcontainer/../../../etc` would pass it alone.
  - In a release build it checks again, reports a failed check with `core::violation::report`,
    and returns `None`, so that no configuration outside the project is offered.
- `workspace_in_container`:
  `#[requires(covers(root, start), "the start directory is inside the project root")]`. In a
  release build the body repeats the check, reports it with `core::violation::report`, and
  returns `None`; guru then opens `remoteWorkspaceFolder` itself.
- `DevcontainerOffer` has an `#[invariant]`: it holds a project in every state but Idle and
  Detecting.
- Discovery builds every path canonically ([§5.2.1](#521-where-configurations-are-looked-for)),
  so these hold by construction; tests with links check that they do.
- Each new `requires` gets a case in `tests/release_contracts.rs`, and a contract test (AGENTS
  §7.5).

### 5.9 Errors

- `parse_config_name` returns `DevcontainerParseError` (line and column). It is added to
  `guru::Error` or listed as carried in `tests/error_types.rs`. A parse error only leaves the
  configuration without a name.
- Discovery errors reach the core as strings in `DevcontainerFound`'s result, as
  `RemoteEvent::Containers` carries the engine's errors today. When the file service's queue is
  full, the app answers at once with `the file service is busy`, so the flow never stays in
  Detecting.
- Start errors are `:Container up`'s, unchanged.

---

## 6. Security

| Threat | Mitigation | Tests |
|--------|------------|-------|
| An untrusted project's `devcontainer.json` runs code on this machine (`initializeCommand`), starts a privileged container, or mounts host paths | Discovery only reads files, with guru's own parser, and never runs the CLI. "Start" needs a trusted folder and asks the trust question first, also when the container exists, because the CLI runs `initializeCommand` on every start | `start_in_an_undecided_folder_asks_the_trust_question_first`, `start_refused_by_trust_returns_to_the_choices`, `detection_runs_no_program` |
| Another local user plants a configuration above the user's folder (`/tmp/.devcontainer.json`, a group-writable shared folder) | The walk stops at directories not owned by the user and at directories anyone can write; `/` and the home directory are never roots (§5.2.2) | `a_world_writable_parent_stops_the_search`, `a_parent_of_another_user_stops_the_search`, `home_is_never_a_root`, `slash_is_never_a_root` |
| A link in an untrusted project leads to a file elsewhere | Candidates are canonicalized before reading; one outside the root is skipped unread (§5.2.3) | `a_configuration_linked_outside_the_root_is_skipped_unread` |
| A decision saved under a name through a link is missed | Discovery reports canonical paths, and "Don't trust" is looked up for both the root and the working directory | `dont_trust_under_either_name_holds_the_offer_back` |
| A key typed for something else starts a container | The question waits until the editor is idle (§5.6.1), and the automatic offer becomes a message once the user has typed | `the_offer_waits_for_an_open_picker`, `keys_typed_before_the_offer_turn_it_into_a_message` |
| Escape sequences or line breaks in `name` or folder names add fake lines to the question | Every outside part goes through `make_visible` before the message is put together; names are cut at 60 grapheme clusters | snapshot `devcontainer_offer_with_control_characters`, `a_name_with_line_breaks_stays_on_one_line` |
| A container labelled to look like the project's is reused | The CLI picks the container by its labels. Anyone who can run containers as the user can already act as the user. Documented in the help | — |
| Resource exhaustion: a huge file, many folders, a pipe named `devcontainer.json` | 1 MiB files, never read past; 256 subfolders examined, 32 configurations kept; regular files only | `discovery_limits_hold`, `discovery_examines_at_most_256_subfolders`, `a_pipe_is_skipped` |
| An offer used to persuade the user to start a hostile container | The default is "Do nothing", and "Start" still asks the trust question, which names `initializeCommand` | `escape_does_nothing` |
| Parser bugs | Fuzz target `fuzz_devcontainer_json` | `tests/fuzz.rs` |

In P4, each row's tests are added to the security review's evidence, or to a short appendix if
the review in `designs/completed/` stays frozen ([Q4](#12-open-questions-and-later-work)).

---

## 7. Responsiveness and Performance

- **Discovery** runs in the file service after the first frame: for each directory walked, a
  `stat` and a candidate check, at most 256 subfolders looked up, and at most 3 + 32 small
  files. NFR-2 (startup) is unaffected.
  P4 confirms this with `measure_startup_latency_and_memory` in `tests/pty.rs`.
- **Starting** keeps `:Container up`'s behavior: a one-hour timeout, and the log streamed in
  bounded lines. Reusing a running container takes the CLI a few seconds; the editor stays
  usable meanwhile.
- No timers are added.

---

## 8. Phases

Sizes are relative, as in the implementation plan: **S** is one focused pull request, **M** a
few, and **L** a series.

### P0 Decisions (done)

The maintainer settled D1–D10 and approved every public item of
[§5.7](#57-types-and-messages) on 2026-12-27, and this plan records the answers.

### P1 Pure core: `core::devcontainer` (S)

*Work:*

- The JSONC reader and `parse_config_name`.
- `DevcontainerProject`, `DevcontainerConfig`, `DetectMode`, and `workspace_in_container`, with
  contracts.
- `DevcontainerParseError`, registered in `tests/error_types.rs`.

*Tests:*

- JSONC: comments in and out of strings, `//` inside a URL string, nested block comments (not
  allowed in JSONC, so an error), trailing commas, commas that follow no value (`{,}`, an
  error), a `//` comment ended by a carriage return, a byte-order mark (and the error columns
  after it), a comment between two numbers (an error, not one number), and an error's line and
  column after comments that span lines.
- Names: missing, not a string (deep arrays and objects, numbers too large for a float), blank,
  with whitespace around them (sixty spaces before the text), longer than 60 grapheme clusters
  (including combining marks and emoji), and in a file that does not parse.
- Projects: a root, start, or configuration with a `..` component.
- Workspace mapping: the root, a subdirectory, and a subdirectory that would leave the root.
- Contract tests and release-contract cases.
- The fuzz target `fuzz_devcontainer_json` in `tests/fuzz.rs`.

*Done when:* the module has no I/O (the layering test passes), all six checks of AGENTS §15
pass, and the fuzz target runs 256 cases in the default suite.

### P2 Discovery, file owners, and configuration (M)

*Work:*

- `FileStat::owner`: the local environment fills it; `MemoryEnv::set_owner`; SSH hosts and
  containers report `None`.
- `files/devcontainer.rs` with `find_devcontainer`, under the rules of §5.2.
- `FileRequest::FindDevcontainer`, `Effect::FindDevcontainer`, and
  `ServiceMessage::DevcontainerFound`, with dispatch in the app, answering with an error when
  the file service's queue is full. The same fix for `Effect::FindProjectConfig`.
- `[container] detect` in `config/mod.rs`.
- The inside-container check, with an injected file check, and the `EditorConfig` fields.

*Tests (over `MemoryEnv`):*

- The nearest root wins.
- Each of the three locations, and several configurations sorted.
- Canonical paths: a working directory and a home directory reached through links.
- `home_is_never_a_root`, also when guru starts there, and `slash_is_never_a_root`.
- `a_world_writable_parent_stops_the_search` and `a_parent_of_another_user_stops_the_search`;
  a directory with no owner reported counts as another user's; for root, root's directories
  are its own.
- `a_configuration_linked_outside_the_root_is_skipped_unread`, also through a linked
  `.devcontainer` folder.
- A directory named `.devcontainer.json`, and `a_pipe_is_skipped`: discovery goes on.
- A file over 1 MiB is offered without a name, and no more than 1 MiB is read.
- A configuration that is not JSON, and a permission error, which the answer carries.
- `a_full_file_service_queue_still_answers`, for both `FindDevcontainer` and
  `FindProjectConfig`.
- `FileStat::owner` from the local environment, in a temporary directory.
- Configuration errors for a bad `detect` value, with file, line, and key path.
- `[container] detect` in a project file is reported and ignored.
- The inside-container check with an injected lookup and file check, and a file check error.

*Done when:* the service answers for a working directory, and nothing in the editor uses it yet.

### P3 The question in the editor (M)

*Work:*

- `core/editor/devcontainer.rs`: `DevcontainerOffer`, the gate of §5.6.1, `typed`, the prompt
  with its sanitized parts, the configuration picker, and every transition of
  [§5.6.2](#562-states).
- The origin in `container_up_waiting` and `container_up_done`.
- Reusing the startup tab page, decided when the start ends, and the subdirectory with its
  fallback in `directory_checked`.
- `export_picker` refusing the configuration list.
- `:Container detect` and its completion.

*Tests* (editor tests that drive `Editor::handle` with service messages, as `remote.rs`'s tests
do):

- `a_project_with_a_devcontainer_is_offered_once_the_state_file_is_read`
- `files_on_the_command_line_hold_the_offer_back` and
  `startup_commands_hold_the_offer_back`
- `detect_always_offers_with_files`, `detect_always_offers_inside_a_container`, and
  `detect_never_offers_nothing`
- `no_offer_inside_a_container` and `dont_trust_under_either_name_holds_the_offer_back`
- `the_offer_waits_for_recovery_and_trust_questions`
- `the_offer_waits_for_an_open_picker`, `the_offer_waits_for_a_popup`,
  `the_offer_waits_for_a_pending_operator_or_count`, `the_offer_waits_for_a_mapping`,
  `the_offer_waits_for_typeahead`, `the_offer_waits_for_askpass`,
  `the_offer_waits_for_startup_commands`, and `the_offer_waits_for_container_up`
- `keys_typed_before_the_offer_turn_it_into_a_message`, and
  `keys_answering_the_trust_question_do_not_count`
- `escape_does_nothing`, and `do_nothing_is_not_offered_again_this_session`
- `start_in_a_trusted_folder_runs_the_cli_with_the_configuration`
- `start_in_an_undecided_folder_asks_the_trust_question_first`
- `start_refused_by_trust_returns_to_the_choices`
- `several_configurations_are_chosen_in_the_picker`, `picking_a_configuration_starts_it`, and
  `escape_in_the_configuration_list_asks_again`
- `ctrl_q_in_the_configuration_list_keeps_the_quickfix_list`
- `a_started_devcontainer_opens_in_the_startup_tab_page`
- `a_started_devcontainer_opens_a_new_tab_page_when_files_are_open`
- `edits_made_during_a_start_keep_their_tab_page`
- `a_started_devcontainer_opens_at_the_working_subdirectory`
- `a_missing_subdirectory_opens_the_workspace`
- `a_workspace_that_is_not_absolute_opens_the_container_default`
- `a_failed_start_shows_the_log`
- `a_late_detection_answer_is_ignored`
- `container_detect_offers_on_demand`, with its messages, and
  `a_discovery_error_is_shown_for_container_detect`
- `container_up_and_detect_do_not_run_together`, in both orders
- `a_name_with_line_breaks_stays_on_one_line`
- An insta snapshot of the question: one configuration with a name, several configurations,
  the trust note, and control characters.

*Done when:* every row of the table in §5.6.2 and every condition of §5.6.1 has a test, and all
checks pass.

### P4 End-to-end, real programs, and documentation (M)

*Work and tests:*

- [`tests/pty.rs`](../tests/pty.rs), with fake `podman` and `devcontainer` scripts on the `PATH`.
  The harness gains a way to start guru in a folder of its temporary home, because the home
  itself is never a root. It removes `container`, `REMOTE_CONTAINERS`, and `CODESPACES` from
  guru's environment, and the tests set `[container] detect = "always"`, so that they behave the
  same in CI and in this repository's devcontainer, which has `/run/.containerenv`:
  - `the_devcontainer_offer_closes_on_escape`: start in a project, see the question, press
    `<Esc>`, and check that no program ran.
  - `the_devcontainer_offer_starts_and_connects`: the fake CLI prints a result, and the fake
    engine's `exec` runs commands on this machine. The tab page shows the workspace.
- [`tests/remote.rs`](../tests/remote.rs), ignored by default and run in the `remote` CI job
  with Podman and the pinned Dev Containers CLI. These pin the CLI's rule of
  [§5.4](#54-what-the-cli-does):
  - a start from the offer creates a container labelled with the folder and configuration, and
    opens the workspace;
  - a second start connects to the same container, also after it was stopped;
  - two configurations of one folder give two containers.
- The startup measurement, to confirm NFR-2.
- The documentation of [§10](#10-documentation).

*Done when:* all six checks of AGENTS §15 pass, the ignored remote tests pass in the
devcontainer, and the help documents every message and key.

---

## 9. Test Plan

| Level | What | Where |
|-------|------|-------|
| Unit (pure) | JSONC, names, workspace mapping, contracts | `src/core/devcontainer.rs` |
| Fuzz | `devcontainer.json` | `tests/fuzz.rs` |
| Service | Discovery over `MemoryEnv`: canonical names, owners, links, candidates, limits; the local owner | `src/files/devcontainer.rs`, `src/env/local.rs` |
| App | Dispatch with a full file-service queue; the inside-container check | `src/app/dispatch.rs`, `src/app/mod.rs` |
| Configuration | `[container] detect`, project-file restriction | `src/config/mod.rs`, `src/config/project.rs` |
| Editor | Every condition of §5.6.1 and transition of §5.6.2 | `src/core/editor/devcontainer.rs` |
| Rendering | The question, with and without the note, and with control characters | `src/ui/snapshots/` |
| Release contracts | Each new `requires` | `tests/release_contracts.rs` |
| End-to-end | Real binary, fake programs | `tests/pty.rs` |
| Real programs | Podman and the Dev Containers CLI, including reuse (ignored by default) | `tests/remote.rs` |

There is no Vim differential test: the feature is guru's own.

---

## 10. Documentation

- **[`runtime/doc/remote.md`](../runtime/doc/remote.md):**
  - a section "Devcontainer detection" `{#devcontainer-detect}`, covering when guru offers and
    when it only shows a message, which directories are searched, the two choices, how the CLI
    reuses the project's container, why starting needs trust even then, and
    `:Container attach` for other containers;
  - `:Cont[ainer] detect` `{#:Container-detect}`;
  - a row for `[container] detect` `{#config-container.detect}`, and the example;
  - a cross-reference from `:Container up`.
- **[`README.md`](../README.md):** one sentence in the feature paragraph, next to
  `:Container up`.
- **Design:** the Discovery and Starting rows of §10.4, and a revision-history row. If
  documents in `designs/completed/` stay frozen, a short design note instead
  ([Q4](#12-open-questions-and-later-work)).
- **[`AGENTS.md`](../AGENTS.md):** §13, for `MemoryEnv::set_owner` and the harness's way to
  start guru in a folder.

---

## 11. Decisions

Settled by the maintainer on 2026-12-27. The review of the same day led to D10 and refined D4,
D5, D7, and D9.

| # | Decision | Outcome |
|---|----------|---------|
| D1 | Order and default of the choices | "Do nothing" comes first and is the default, so that `<Esc>` and `<CR>` never start anything, as "Not now" in the trust question |
| D2 | What "start a new devcontainer" does when one exists for the project | Follow the CLI: `devcontainer up` reuses the container it made for this folder and configuration, running or stopped, and creates one only when there is none ([§5.4](#54-what-the-cli-does)) |
| D3 | Which existing containers count as the project's | Follow the CLI: those labelled with the project's folder and configuration. Since the CLI reuses them, "Connect to existing devcontainer" is dropped, and the question has two choices. `:Container attach` connects to other containers |
| D4 | Offer in a project marked "Don't trust" | No automatic offer there, under the root's name or the working directory's; `:Container detect` still asks |
| D5 | Where the connection opens | Reuse the startup tab page if, when the start ends, it has one window showing only the empty buffer; else open a new tab page |
| D6 | A manual trigger | Add `:Container detect` |
| D7 | How far discovery walks up | Stop below the home directory when inside it, else up to `/`; the home directory and `/` are never roots, and home is compared in canonical form *(refined)* |
| D8 | Reading JSON with comments | guru's own small reader, fuzzed, with no new dependency; it reads only `name` |
| D9 | The trigger and its setting | `[container] detect = "auto"`, offering at startup only without file or `+{command}` arguments and outside a container; `"always"`, also inside a container; and `"never"` *(refined)* |
| D10 | Whose directories discovery trusts | Like Git's ownership check: only directories the user owns and not everyone may write; the walk stops at the first other one (§5.2.2). This needs `FileStat::owner` |

**Approvals:**

- Approved on 2026-12-27: the public API additions of [§5.7](#57-types-and-messages), first as
  listed and then with the review's changed and new items, and D10.
- No new dependency (D8), no `unsafe`, and no deviation from Vim: the feature is guru's own.

---

## 12. Open Questions and Later Work

| # | Question |
|---|----------|
| Q1 | Should guru remember "don't offer again" per project in the state file? That would need a third choice, or a `:Container detect never` command. |
| Q2 | Should a global `:cd` into another project offer again? |
| Q3 | *(Settled by D2: the CLI starts a stopped container of the project.)* |
| Q4 | Where should the design be recorded now that the 1.0 design and review are in `designs/completed/`: update them, or add a new design note? |
| Q5 | After connecting, should buffers of local files inside the project be offered for reopening at their container locations? |
| Q6 | Should `:Container attach` without a name open the running containers in the picker instead of a message listing? It is the way to connect to a container the CLI did not make. |
| Q7 | Should `:Container up` without a working directory configuration walk up as discovery does? |
| Q8 | `next_trust_question` checks only for an open prompt, so the trust question, too, can appear over a picker and take its keys. Should it use the gate of §5.6.1? |
| Q9 | `export_picker` refuses only the command and help lists. Should the other lists the core fills (agent sessions, code actions) be refused too? |

Later work: devcontainers of projects on SSH hosts (the CLI and the engine would run there).

---

## 13. Requirements Traceability

| Requirement | Phases | Main tests |
|-------------|--------|------------|
| R1 Detect automatically | P2, P3 | `a_project_with_a_devcontainer_is_offered_once_the_state_file_is_read`, discovery tests |
| R2 Two choices | P3 | the question's snapshot, `escape_does_nothing` |
| R3 Start and connect | P3, P4 | `start_in_a_trusted_folder_runs_the_cli_with_the_configuration`, `the_devcontainer_offer_starts_and_connects` |
| R4 Reuse the project's container | P4 | the real-program reuse tests in `tests/remote.rs` |
| R5 *(withdrawn)* | — | — |
| R6 Do nothing closes | P3 | `escape_does_nothing`, `do_nothing_is_not_offered_again_this_session` |
| R7 Trust before starting | P3 | `start_in_an_undecided_folder_asks_the_trust_question_first`, `start_refused_by_trust_returns_to_the_choices`, `dont_trust_under_either_name_holds_the_offer_back` |
| R8 UI never blocks; services answer | P2, P3 | discovery runs in the file service; `a_full_file_service_queue_still_answers`, `a_late_detection_answer_is_ignored` |
| R9 Fuzz target | P1 | `tests/fuzz.rs` |
| R10 Local projects only | P3 | `container_detect_offers_on_demand` (remote working directory message) |
| R11 No key taken for something else | P3 | the `the_offer_waits_for_*` tests, `keys_typed_before_the_offer_turn_it_into_a_message` |
| R12 Only configurations the user placed | P2 | `home_is_never_a_root`, `slash_is_never_a_root`, `a_world_writable_parent_stops_the_search`, `a_parent_of_another_user_stops_the_search`, `a_configuration_linked_outside_the_root_is_skipped_unread` |

---

## 14. Risks

| Risk | Mitigation |
|------|------------|
| The Dev Containers CLI changes its labels or how it finds a container | The real-program tests in `tests/remote.rs` run against the CLI version pinned in CI (`DEVCONTAINERS_CLI_VERSION`); a change fails the reuse tests |
| The question becomes a nuisance | Offered only at startup without files or commands by default, once per session, only before the user types, with "Do nothing" as the default; `[container] detect = "never"` turns it off |
| The ownership rule hides the configuration of a shared project another user owns | The help explains the rule; `:Container up` in that folder still starts it |
| Users expect to pick any running container from the offer | The help points to `:Container attach`, and Q6 considers a picker for it |
| A misread `devcontainer.json` | guru reads only the name; an unreadable file is still offered, and the CLI reports its own errors |

---

## 15. Review of 2026-12-27

A review of the plan against the code found four high, four medium, and two low problems. Each
was checked against the code before the plan was changed.

| # | Finding | Severity | Addressed in |
|---|---------|----------|--------------|
| 1 | Paths that are not canonical break `covers(root, start)` and trust lookups, and a link can lead discovery outside the root | High | §5.2.1 (canonical start and home), §5.2.3 (links), §4.1 and §4.3 (trust under both names), §5.8. guru's working directory is usually canonical already, so the contract failure needed a working directory or home reached through a link; the fix covers both |
| 2 | Walking up outside home reaches `/tmp` and other users' directories; starting in home | High | §5.2.2, D7, D10, R12; `FileStat::owner` |
| 3 | An offer that arrives late takes keys typed into a picker or an operator | High | §5.6.1, R11. A related case the review did not name: `s` is also a Normal-mode command, so the automatic offer becomes a message once the user has typed (§4.1) |
| 4 | A full file-service queue leaves the flow in Detecting, and `project_pending` set | High | §5.1, §5.9, P2: the app answers with an error, for both requests |
| 5 | Inside this repository's devcontainer, the end-to-end tests would never see the offer | Medium | D9 (`"always"` also inside a container), §5.2.4 (injected file check), P4 (the harness) |
| 6 | "None found" and an error are told apart; directories, pipes, and large files as candidates | Medium | §5.7 (`DevcontainerFound`'s result), §5.2.3 |
| 7 | `pick` closes the picker before acting; `<C-q>` would replace the quickfix list | Medium | §5.6.2 ("The picker's order"), §4.3 step 1, Q9 |
| 8 | A start while `:Container up` runs; reusing a tab page after a long start; a missing subdirectory | Medium | §5.6.1, §4.3 steps 3 and 4, §5.5 |
| 9 | `DevcontainerParseError` unused; JSONC positions and joined tokens | Low | §5.3, §5.7 (`parse_config_name`) |
| 10 | Line breaks in a name add fake lines; a workspace that is not an absolute path | Low | §4.2 (`make_visible` on each part, grapheme clusters), §5.5. `container_up_done` already falls back to `container://{name}` when the workspace is missing or not absolute; the plan keeps that |

---

## 16. Revision History

| Date | Change |
|------|--------|
| 2026-12-26 | First draft, with three choices. |
| 2026-12-27 | The maintainer settled D1–D9. Following the CLI (D2, D3), "Connect to existing devcontainer" is dropped: "Start devcontainer" reuses the project's container. Removed the survey of running containers, image matching, and their types, tests, and phase; R4 revised, R5 withdrawn, Q3 settled. Links point to the `completed/` folders. |
| 2026-12-27 | The maintainer approved the public items of §5.7. Addressed the review of the same day (§15): canonical discovery, the ownership rule (D10, `FileStat::owner`), links and candidates, the gate before the question and the rule for keys typed earlier, answers from a busy file service, `"always"` inside a container, the picker's order and `<C-q>`, tab reuse decided at the end of a start, the subdirectory fallback, `parse_config_name`, and sanitized parts of the question. Added R11, R12, Q8, and Q9; refined D4, D5, D7, and D9. |
| 2026-12-27 | The maintainer approved D10 and the public items the review changed or added. The plan is ready for P1. |
| 2026-12-28 | P1 implemented, then corrected after its code review (`code_reviews/feature-devcontainer-detection.md`): names lose the whitespace around them before the cut, so they are never blank; paths with a `..` component are refused at `DevcontainerProject::new`; a comma that follows no value stays an error; a `name` that is not a string is skipped without being built; `//` comments end at a carriage return; and a byte-order mark is dropped before parsing (§5.3, §5.8, §8). |
| 2026-12-31 | P2 to P4 implemented. Discovery, `FileStat::owner`, and `[container] detect` (P2); the offer, `:Container detect`, and the picker of configurations (P3); end-to-end tests, real-program tests of the CLI's reuse rule, the startup measurement (the question is shown 30 ms after the process starts, as is the first frame), and the documentation, with a design note for the §10.4 rows and the security table while Q4 is open (P4). Differences from the plan: `files::ServiceConfig` gained `home` and `uid`; `:Container up` is refused while an offer the user was asked, or `:Container detect`, is under way, and an automatic offer not yet asked gives way to it; an end of `:Container up` with no run under way is ignored; pasted text counts as typed, except at a question; the real-program tests drive the editor core with the real services, because the `remote` CI job runs only `tests/remote.rs`. |
| 2027-01-01 | Corrected after the code review of P2 to P4 (`code_reviews/feature-devcontainer-detection.md`): the tests' project folders have a mode of their own, checked again under `umask 000` (H-1); the question, and the message of the automatic offer, wait for typed keys still queued, a command under way, `:Trust` reading a changed configuration, and agent questions, and keys held while input waits count as typed (M-1, §5.6.1); discovery examines at most 256 subfolders (M-2, §5.2); the trust note names the folder whose decision holds the start back, and `:Trust` acts on the devcontainer project's root (M-3, §4.2); a tab page with a directory of its own is not reused, and `+Container up` holds the automatic offer back (L-1); `MemoryEnv` and the local environment report a loop of links as `SymlinkLoop` (L-2). The corrections and their tests are listed in the design note. |
