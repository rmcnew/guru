# Design: Devcontainer Detection

- **Status:** built: phases P1 to P4 of the
  [plan](../plans/feature-devcontainer-detection_2026-12-26.md), corrected after the code
  review of 2026-12-31 ([below](#corrections-after-the-code-review-of-2026-12-31)).
- **What this is:** the settled design as built. It replaces, for this feature, the Discovery
  and Starting rows of §10.4 of the [initial design](completed/initial_design_2026-12-13.md),
  and it adds this feature's threats to the evidence of the
  [1.0 security review](completed/security_review_2026-12-25.md). Both documents stay as they
  were. The plan holds the reasoning, the state table, and the traceability.
- **Where it goes:** the plan's Q4 asks whether the documents in `designs/completed/` are
  updated or a design note is kept. Until it is settled, this note stands in for both changes.

## §10.4, revised rows

| Aspect | Design |
|--------|--------|
| Discovery | Runs in the file service (`files/devcontainer.rs`), from the canonical working directory up. In each directory it looks for `.devcontainer/devcontainer.json`, `.devcontainer.json`, and `.devcontainer/<name>/devcontainer.json` (subfolders sorted by name: the first 256 are examined, with a configuration or without, and at most 32 configurations are kept). The first directory with any of them is the project root, and all its configurations are offered. The walk stops below the canonical home directory and at `/`, which are never roots. It also stops at the first directory that the user does not own (`FileStat::owner`; an environment that reports no owner counts as another user's) or that everyone may write, as Git's ownership check does (D10). Each candidate is canonicalized, and one that leads outside the root is skipped without being read. Only regular files are read, at most 1 MiB; a larger one is offered without its name. A loop of links is an error, as a permission error is, and not a missing candidate. guru's own JSON-with-comments reader (`core/devcontainer.rs`) takes `name` and nothing else. No program runs. Local projects only. |
| Offering | Automatic at startup with `[container] detect = "auto"` (the default): without file or `+{command}` arguments, in a local working directory, outside a container (`/run/.containerenv`, `/.dockerenv`, or the variables `container`, `REMOTE_CONTAINERS`, `CODESPACES`), and not in a folder marked "Don't trust" under the root's, the start's, or the working directory's name. `"always"` also offers inside a container; `"never"` never offers. A project file may not set it. `:Container detect` asks on demand in a local working directory, whatever the setting, the arguments, or the trust decision. The question has two choices: "Do nothing", the default, also picked by `<Esc>`, `<CR>`, and `CTRL-C`; and "Start devcontainer". It waits until the editor is idle: Normal mode with no command under way (a `:g`, `:normal`, or `:cdo` that waits), no view, popup, or question open or waiting (trust questions, `:Trust` reading the approved copy of a changed project configuration, agent questions), no keys pending, queued, or held, typed ones included, and startup done. If the user has typed a key or pasted text outside a question before an automatic offer is shown, guru shows a message naming `:Container detect` instead, because `s` is also a Normal-mode command; a key held while a file is read counts, even if an interrupt drops it. The message waits for the editor to be idle too, so that it does not replace another view. No automatic offer is looked for while `:Container up` runs or waits for its trust question (`+Container up`). |
| Starting | `:Container up`, run as before, also starts what the offer chose. "Start devcontainer" chooses the configuration: the only one, or one picked in the picker when there are several. It then takes `:Container up`'s path with the root and `--config <file>`: the trust gate first, asking the trust question in an undecided folder, because the CLI runs `initializeCommand` on this machine on every start, also when the container exists; then `devcontainer up --workspace-folder <root> --docker-path <engine> --config <file>`. The CLI reuses the container labelled with the folder and the configuration (`devcontainer.local_folder`, `devcontainer.config_file`), running or stopped, and creates one otherwise; two configurations of one folder give two containers. The connection opens at the working directory's place in `remoteWorkspaceFolder`. It reuses the startup tab page if, when the start ends, that page has one window, with no working directory of its own nor the tab page's (`:lcd`, `:tcd`), showing only the empty buffer; otherwise it opens a new tab page. If that place is not a directory in the container, the workspace folder opens instead, with a message. A refused trust question, or a folder not trusted, returns to the choices with a note naming the folder whose decision holds the start back and the command that asks about it again (`:Trust {folder}`); `:Trust` without an argument acts on the devcontainer project's root when the current file or working directory is in it, so that it asks about the folder the start needs from a folder below the root or through a link. A failed start shows the CLI's log and `:Container detect offers again`. |

## Where the parts are

| Part | Where |
|------|-------|
| JSON with comments, names, `DevcontainerProject`, `workspace_in_container` | `core/devcontainer.rs` (P1) |
| A file's owner | `env::FileStat::owner`: the local environment reports it; SSH hosts and containers report none |
| Discovery | `files/devcontainer.rs`, behind `FileRequest::FindDevcontainer`, answered with `ServiceMessage::DevcontainerFound`; the file service gets the home directory and the user's id through `ServiceConfig` |
| The setting | `[container] detect` in `config/mod.rs` |
| The inside-a-container check, and answers from a full file-service queue | `app/mod.rs`, `app/dispatch.rs` |
| The offer: its states, the gate, the question, the picker, trust, and the tab page | `core/editor/devcontainer.rs` (P3) |
| `:Container detect`, and where a start came from (`UpOrigin`) | `core/editor/remote.rs` |

## Security

This table adds the feature's threats to the 1.0 security review's evidence.

| Threat | Mitigation | Tests |
|--------|------------|-------|
| An untrusted project's `devcontainer.json` runs code on this machine (`initializeCommand`), starts a privileged container, or mounts host paths | Discovery only reads files, with guru's own parser, and never runs the CLI. "Start" needs a trusted folder and asks the trust question first, also when the container exists | `start_in_an_undecided_folder_asks_the_trust_question_first`, `start_refused_by_trust_returns_to_the_choices` (`core/editor/devcontainer_tests.rs`); `detection_runs_no_program` (`files/devcontainer.rs`); `the_devcontainer_offer_closes_on_escape` (`tests/pty.rs`) |
| Another local user plants a configuration above the user's folder (`/tmp/.devcontainer.json`, a group-writable shared folder) | The walk stops at directories the user does not own and at directories everyone may write; `/` and the home directory are never roots | `a_world_writable_parent_stops_the_search`, `a_parent_of_another_user_stops_the_search`, `a_directory_without_an_owner_counts_as_another_users`, `home_is_never_a_root`, `the_home_directory_is_compared_by_its_canonical_name`, `slash_is_never_a_root` (`files/devcontainer.rs`) |
| A link in an untrusted project leads to a file elsewhere | Candidates, and the `.devcontainer` folder, are canonicalized before reading; one outside the root is skipped unread | `a_configuration_linked_outside_the_root_is_skipped_unread`, `a_linked_devcontainer_folder_outside_the_root_is_skipped_unread` (`files/devcontainer.rs`) |
| A decision saved under a name through a link is missed | Discovery reports canonical paths, and "Don't trust" is looked up for the root, the start, and the working directory; the note names the folder whose decision holds the start back | `dont_trust_under_either_name_holds_the_offer_back`, `the_trust_note_leads_to_a_start`, `trust_without_an_argument_asks_about_the_devcontainer_root` |
| A key typed, or text pasted, for something else starts a container | The question waits until the editor is idle, and the automatic offer becomes a message once the user has typed or pasted | `the_offer_waits_for_an_open_picker`, `the_offer_waits_for_typed_keys_not_yet_run`, `the_offer_waits_for_a_command_under_way`, `the_offer_waits_for_agent_questions`, `the_offer_waits_for_trust_to_show_a_changed_configuration`, `keys_typed_before_the_offer_turn_it_into_a_message`, `a_paste_before_the_offer_turns_it_into_a_message`, `keys_held_while_a_file_is_read_count_as_typed` |
| Escape sequences or line breaks in `name` or folder names add fake lines to the question | Every outside part goes through `make_visible` before the question is put together; names are cut at 60 grapheme clusters | snapshot `devcontainer_offer_with_control_characters` (`ui/render.rs`), `a_name_with_line_breaks_stays_on_one_line` |
| A container labelled to look like the project's is reused | The CLI picks the container by its labels. Anyone who can run containers as the user can already act as the user. The help says so | — |
| Resource exhaustion: a huge file, many folders, a pipe named `devcontainer.json` | Files of at most 1 MiB, never read past; at most 256 subfolders examined and 32 configurations kept; regular files only | `discovery_limits_hold`, `discovery_examines_at_most_256_subfolders`, `a_file_over_the_limit_is_offered_without_a_name_and_not_read`, `a_pipe_is_skipped` (`files/devcontainer.rs`) |
| An offer used to persuade the user to start a hostile container | The default is "Do nothing", and "Start" still asks the trust question, which names `initializeCommand` | `escape_does_nothing` |
| A project file turns detection on | `[container] detect` may be set only in the user's configuration | `container_detect_in_a_project_file_is_reported_and_ignored` (`config/mod.rs`) |
| Parser bugs | Fuzz target | `fuzz_devcontainer_json` (`tests/fuzz.rs`) |

Tests without a file named are in `core/editor/devcontainer_tests.rs`. The CLI's rule for
reusing containers is pinned against the version CI installs (`DEVCONTAINERS_CLI_VERSION`)
by the ignored tests in `tests/remote.rs`.

## Where the build differs from the plan

- `files::ServiceConfig` gained `home` and `uid`, which §5.7 of the plan did not list: the
  file service needs them to stop the walk. `app::run` passes the effective user id; without
  one, discovery finds nothing.
- `:Container up` is refused with `guru: the devcontainer question is already open` while an
  offer the user has been asked, or `:Container detect`, is under way. An automatic offer that
  has not been asked yet gives way to it and ends.
- An end of `:Container up` that arrives when no run is under way is ignored.
- Pasted text counts as typed, as it does where the terminal sends it as keys; text pasted
  while a question is open does not, since it does not answer the question.
- The real-program tests drive the editor core with the real services rather than the binary,
  because the `remote` CI job runs only `tests/remote.rs`.

## Corrections after the code review of 2026-12-31

The review is [`code_reviews/feature-devcontainer-detection.md`](../code_reviews/feature-devcontainer-detection.md).

| Finding | Correction | Regression tests |
|---------|------------|------------------|
| H-1 | The tests' project folders are made with mode 755, whatever the umask | `files/devcontainer.rs::the_tests_on_this_machine_pass_whatever_the_umask`, `tests/pty.rs::the_devcontainer_tests_pass_whatever_the_umask`, `tests/remote.rs::the_devcontainer_fixture_is_offered_whatever_the_umask`: each runs its tests again in a child process with `umask 000` |
| M-1 | The question waits for typed keys still queued, a command under way, an insert session, `:Trust` reading the approved configuration, and agent questions; the automatic offer's message waits for the same; a key or paste held while input waits counts as typed | `the_offer_waits_for_typed_keys_not_yet_run`, `the_offer_waits_for_a_command_under_way`, `the_offer_waits_for_agent_questions`, `the_offer_waits_for_trust_to_show_a_changed_configuration`, `the_message_waits_for_an_open_view`, `keys_held_while_a_file_is_read_count_as_typed` |
| M-2 | Discovery examines at most 256 subfolders of `.devcontainer` | `files/devcontainer.rs::discovery_examines_at_most_256_subfolders` |
| M-3 | The note names the folder whose decision holds the start back, with `:Trust {folder}`; `:Trust` without an argument acts on the devcontainer project's root | `the_trust_note_leads_to_a_start`, `trust_without_an_argument_asks_about_the_devcontainer_root`, and the snapshot `devcontainer_offer_with_the_trust_note` |
| L-1 | A tab page or window with a working directory of its own is not reused; no automatic offer is looked for while `:Container up` runs or waits | `a_tab_page_with_a_directory_of_its_own_is_not_reused`, `container_up_at_startup_holds_the_offer_back` (formerly `the_offer_waits_for_container_up`) |
| L-2 | `MemoryEnv` reports a loop of links as `SymlinkLoop` to `stat`, reads, and `canonicalize`; the local environment reports `ELOOP` as `SymlinkLoop` too, where it reported `Other` | `files/devcontainer.rs::a_loop_of_links_is_an_error`, `tests/env_conformance.rs::a_loop_of_links_is_reported_by_every_lookup` |

Tests without a file named are in `core/editor/devcontainer_tests.rs`. Each regression test
was run against the code with its correction taken out, and failed.
