# Code Review: Devcontainer Detection (Full Feature Implementation)

- **Commit Reviewed:** `b07cd928642650f5c35850eaf4a458cc889bebefdfd7869273b4d600e07eedf0` (`devcontainer-detection feature implementation`) — 40 files changed (+4,080 / −105 lines)
- **Branch:** `feature-devcontainer-detection` (`HEAD` at `b07cd928`)
- **Author:** Richard Scott McNew
- **Date:** 2026-12-31
- **Reference Specifications:**
  - [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md)
  - [devcontainer-detection_2026-12-31.md](file:///workspaces/guru/designs/devcontainer-detection_2026-12-31.md)
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md) (§4.2 layering, §10.4 containers, §21 security model, D34 contracts)
  - [security_review_2026-12-25.md](file:///workspaces/guru/designs/completed/security_review_2026-12-25.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md)

---

## 1. Executive Summary

Commit `b07cd928` delivers **Phases P2–P4** of [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) and resolves **all 5 findings** from the prior 2026-12-28 Phase P1 review of `c1374bd`:

- **P1 review remediation verified:** All 5 prior findings in [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs) — `cut_name` trimming before/after grapheme truncation, `within()` rejecting `..` path components, `after_value` rejecting lone/leading commas in `{,}` / `[,]`, zero-DOM `NameValueVisitor`, and CR-terminated `//` comments plus stripped leading UTF-8 BOM — are fixed and covered by unit/fuzz tests.
- **P2 (discovery, metadata, and configuration):** Adds `FileStat::owner` / `MemoryEnv::set_owner`, pre-trust discovery in [files/devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs), `Effect::FindDevcontainer` / `ServiceMessage::DevcontainerFound`, `[container] detect` (rejected in project config), and inside-container detection.
- **P3 (editor offer flow, commands, and tab handling):** Adds [core/editor/devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs) and [devcontainer_tests.rs](file:///workspaces/guru/src/core/editor/devcontainer_tests.rs), `:Container detect` with completion, trust handoff, picker for multi-config projects, startup tab reuse, and missing-subdirectory fallback.
- **P4 (UI snapshots, end-to-end tests, and docs):** Adds 4 `insta` snapshots in `src/ui/snapshots/`, PTY tests in [pty.rs](file:///workspaces/guru/tests/pty.rs), real-container tests in [remote.rs](file:///workspaces/guru/tests/remote.rs), and updates [remote.md](file:///workspaces/guru/runtime/doc/remote.md), [README.md](file:///workspaces/guru/README.md), and [AGENTS.md](file:///workspaces/guru/AGENTS.md).

The implementation preserves strict layering, zero-`unsafe` discipline, zero new dependencies, clean clippy/rustfmt/rustdoc/audit results, and careful pre-trust isolation. The review found **0 Critical**, **1 High**, **3 Medium**, and **2 Low** issues:

| # | Severity | Finding |
|---|----------|---------|
| [H-1](#h-1-test-fixtures-fail-deterministically-under-umask-0000) | High | Test fixtures in `files::devcontainer::tests::a_pipe_is_skipped`, `tests/pty.rs::devcontainer_project`, and `tests/remote.rs::devcontainer_project` omit explicit `0o755` directory modes and fail under `umask 0000` |
| [M-1](#m-1-key-safety-gate-gaps-in-the-devcontainer-offer-flow-r11) | Medium | `devcontainer_question_ready()`, `next_devcontainer_offer()`, and `handle_key()` leave narrow key-stealing and ordering gaps (typeahead, open modes/dialogs, agent questions, and held input) |
| [M-2](#m-2-unbounded-subfolder-scanning-in-pre-trust-discovery) | Medium | `subfolder_configs()` caps only *collected* configs (`32`), not *examined* `.devcontainer/*` subdirectories, allowing pre-trust DoS against the single-task file service |
| [M-3](#m-3-trust-workflow-dead-end-from-subdirectories-or-symlinks) | Medium | `TRUST_NOTE` omits `:Trust`, and `Editor::trust_target(None)` ignores the discovered devcontainer root, leaving `:Container detect` → `s` stuck when run from a subdirectory or symlinked path |
| [L-1](#l-1-startup-tab-reuse-and-state-load-edge-cases) | Low | `startup_tab_reusable()` omits tab/window cwd checks (`:tcd`), and `devcontainer_state_loaded()` does not guard against active container-up state under `+Container up` with `detect = "always"` |
| [L-2](#l-2-memoryenvresolve-masks-symlink-loop-errors-as-notfound) | Low | `MemoryEnv::resolve` returns `None` on `hops > MAX_SYMLINKS`, mapped to `EnvErrorKind::NotFound` instead of `EnvErrorKind::SymlinkLoop` |

---

## 2. Verification & Plan Compliance Matrix

### 2.1 Verification Commands Run on `b07cd928`

| Check | Result | Details |
|-------|--------|---------|
| `cargo fmt -- --check` | PASS | Clean formatting |
| `cargo clippy --locked --all-targets --all-features -- -D warnings -D clippy::unwrap_used -D clippy::expect_used` | PASS | 0 warnings |
| `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features` | PASS | 0 warnings |
| `cargo test --locked --doc --all-features` | PASS | 189 passed; 0 failed; 1 ignored |
| `cargo test --release --locked --all-features --test release_contracts` | PASS | 15 passed; 0 failed |
| `cargo tree --locked --duplicates -e normal` / `-i crossterm -e normal` | PASS | Single `crossterm v0.29.0`; 0 new dependencies |
| `cargo audit --no-fetch` | PASS | 1,720 advisories, 414 dependencies, 0 vulnerabilities |
| Static scan of all 40 touched files (non-test production code) | PASS | 0 `unsafe`, 0 `.unwrap()`/`.expect()`, 0 new `panic!`/`todo!`/`unimplemented!`/`unreachable!`, 0 `#[allow(...)]` (only pre-existing `DebugPanic` hook in `src/app/dispatch.rs`) |
| `INSTA_UPDATE=no cargo test --locked --all-targets --all-features --no-fail-fast` | PASS* | All integration suites pass: `cli` (4), `diff_vim` (1), `editing` (4), `error_types` (2), `file_changes` (20), `fuzz` (15), `layering` (13), `lsp_servers` (1 + 3 ignored), `remote` (21 ignored), `remote_matrix` (8), `benches/baseline.rs`. See below for the 4 sandbox/`umask`-sensitive failures. |
| `umask 0022` re-run of `a_pipe_is_skipped` and `the_devcontainer_offer` | PASS | `files::devcontainer::tests::a_pipe_is_skipped`: 1 passed (0.01s); `pty::the_devcontainer_offer_*`: 2 passed (0.56s) |

> [!NOTE]
> **Failures under ambient sandbox defaults:**
> - **Feature-related ([H-1](#h-1-test-fixtures-fail-deterministically-under-umask-0000)):** Under default `umask 0000`, `lib` reported 1,892 passed / 2 failed (`files::devcontainer::tests::a_pipe_is_skipped` failed because temp directories were created with mode `0o777`), and `pty` reported 30 passed / 2 failed (`the_devcontainer_offer_closes_on_escape` and `the_devcontainer_offer_starts_and_connects` timed out for the same reason). All three pass immediately under `umask 0022`.
> - **Pre-existing sandbox userns limitations (unrelated to `b07cd928`):** `env::hostpath::tests::a_replacement_keeps_the_files_group` (`chgrp: EINVAL` for unmapped GID `4242`) and `tests/env_conformance.rs::local_read_only_follows_the_users_write_access` (`left: true, right: false` without `CAP_DAC_OVERRIDE` on `0o400`).
> - **Skipped by sandbox boundary:** The 21 ignored `tests/remote.rs` tests require Podman (`/run` is read-only) or starting an `sshd` listener, and could not run inside the sandbox.

### 2.2 Plan Phase Coverage

| Phase | Scope | Status |
|-------|-------|--------|
| P1 | Pure core (`core::devcontainer`), JSONC parser, `DevcontainerProject`, `DetectMode`, `workspace_in_container`, fuzz & release-contract tests | Complete — all 5 prior P1 review items verified fixed |
| P2 | `FileStat::owner`, `MemoryEnv::set_owner`, `files::devcontainer`, `Effect::FindDevcontainer` / `ServiceMessage::DevcontainerFound`, `[container] detect`, inside-container check | Complete — see [M-2](#m-2-unbounded-subfolder-scanning-in-pre-trust-discovery), [L-2](#l-2-memoryenvresolve-masks-symlink-loop-errors-as-notfound) |
| P3 | `core::editor::devcontainer`, idle-gated offer prompt, `:Container detect`, completion, trust flow, picker, tab reuse, subdirectory fallback | Complete — see [M-1](#m-1-key-safety-gate-gaps-in-the-devcontainer-offer-flow-r11), [M-3](#m-3-trust-workflow-dead-end-from-subdirectories-or-symlinks), [L-1](#l-1-startup-tab-reuse-and-state-load-edge-cases) |
| P4 | UI snapshots (`make_visible`), PTY tests, real-container tests, `runtime/doc/remote.md`, `README.md`, `AGENTS.md` | Complete — see [H-1](#h-1-test-fixtures-fail-deterministically-under-umask-0000) |

---

## 3. Detailed Findings

### H-1: Test fixtures fail deterministically under `umask 0000`

- **Severity:** High
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs#L514-L518) (`a_pipe_is_skipped`)
  - [pty.rs](file:///workspaces/guru/tests/pty.rs#L1209-L1217) (`devcontainer_project`)
  - [remote.rs](file:///workspaces/guru/tests/remote.rs#L1242-L1260) (`devcontainer_project`)
- **Impact:** Deterministic failure of 3 feature tests (and likely the ignored `tests/remote.rs` devcontainer tests) in containers, CI runners, or developer shells using `umask 0000`.
- **Root Cause:** Production discovery in [devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs#L64-L65) intentionally stops when a directory is world-writable (`stat.mode & OTHERS_WRITE != 0`, where `OTHERS_WRITE = 0o002`). However, the test fixtures create project directories using plain `std::fs::create_dir` / `std::fs::create_dir_all` without setting permissions:
  - `src/files/devcontainer.rs:516`: `std::fs::create_dir_all(app.join(".devcontainer"))` → `0o777` under `umask 0000`, so `find_devcontainer` returns `Ok(None)` and `.expect("a project")` panics.
  - `tests/pty.rs:1211`: `std::fs::create_dir_all(project.join(".devcontainer"))?` → `0o777`, causing `the_devcontainer_offer_closes_on_escape` and `the_devcontainer_offer_starts_and_connects` to time out waiting for the offer prompt.
  - `tests/remote.rs:1248,1258`: `std::fs::create_dir_all(...)` and `std::fs::create_dir(root.join("src"))` have the same latent failure when run under `umask 0000`.
- **Verification:** Re-running `a_pipe_is_skipped` and both `the_devcontainer_offer` PTY tests with `umask 0022` passed immediately (`1 passed` in 0.01s; `2 passed` in 0.56s).
- **Recommended Fix:** Explicitly set mode `0o755` (or `0o700`) via `PermissionsExt::from_mode` on the created project and `.devcontainer` directories (and any parent directories inside the tempdir up to the tempdir root) in all three test helpers so tests do not depend on the ambient process `umask`.

---

### M-1: Key-safety gate gaps in the devcontainer offer flow (R11)

- **Severity:** Medium
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L289-L334) (`next_devcontainer_offer`, `devcontainer_question_ready`)
  - [mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L988-L993) (call ordering in effect collection)
  - [mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L1348-L1375) (`handle_key`)
- **Impact:** In narrow race or busy-editor scenarios, the automatic or `:Container detect` offer prompt can appear while input is active or competing dialogs exist, risking hijacking a keystroke (such as `s` for "Start devcontainer") or prematurely turning a queued offer into a passive info message.
- **Details:**
  1. **Incomplete typeahead check:** `devcontainer_question_ready()` ([devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L323)) checks `!self.has_typeahead()`, which covers only stuffed/macro typeahead rather than `self.typeahead.is_empty()` — missing queued user keys remaining in `typeahead.typed` after a `TYPEAHEAD_SLICE` yield.
  2. **Missing busy-state and dialog guards:** `devcontainer_question_ready()` does not check:
     - `self.insert.is_none()`
     - `!self.in_frame()`
     - `self.trust.config_diff.is_none()`
     - `self.agents.questions.is_empty()` — and `next_devcontainer_offer()` is called at [mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L988), *ahead* of `next_agent_question()` at line 993.
  3. **Premature `offer.typed` fallback:** `next_devcontainer_offer()` ([devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L293-L306)) emits the fallback `self.info(...)` message and resets `self.devcontainer.idle()` *before* checking `self.devcontainer_question_ready()`, so it can replace the prompt while another view/modal is still open.
  4. **Held keys do not mark `typed`:** `handle_key()` ([mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L1354-L1370)) pushes queued keys into `self.typeahead` and returns early while `self.holds_input()` is `true`, never invoking `process_key()`. If the user types during startup read and interrupts with `<C-c>`, `offer.typed` remains `false`.
- **Recommended Fix:**
  - Replace `!self.has_typeahead()` with `self.typeahead.is_empty()`.
  - Add `self.insert.is_none()`, `!self.in_frame()`, `self.trust.config_diff.is_none()`, and `self.agents.questions.is_empty()` to `devcontainer_question_ready()` (and ensure consistent priority between `next_agent_question()` and `next_devcontainer_offer()`).
  - Gate the `offer.typed` fallback behind `devcontainer_question_ready()` (or at least closed views/no competing prompt) so it does not fire underneath an open modal.
  - Mark `devcontainer.typed = true` when non-`<C-c>` user keys are queued in `handle_key()` while `holds_input()` is active (or check `!self.typeahead.is_empty()` in the fallback condition as well).

---

### M-2: Unbounded subfolder scanning in pre-trust discovery

- **Severity:** Medium
- **Locations:** [devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs#L110-L156) (`subfolder_configs`)
- **Impact:** Pre-trust local startup DoS / UI service stall when opening a directory containing a `.devcontainer/` folder with tens of thousands of empty subdirectories or broken symlinks.
- **Root Cause:** `subfolder_configs()` stops once `collected == MAX_SUBFOLDER_CONFIGS` (`32`), but increments `collected` only when `configs.len() > before` — i.e., only when a subfolder actually contains a valid `devcontainer.json` ([devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs#L149-L153)). Every non-config directory or symlink entry in `folders` still runs `candidate(...)` → sequential `env.canonicalize(...)` calls on the single-task `files::run_service` loop, with no cap on total entries inspected.
- **Recommended Fix:** Add a separate cap on examined subfolders (e.g., `const MAX_SUBFOLDERS_EXAMINED: usize = 256;`), stop and log a warning when either `MAX_SUBFOLDER_CONFIGS` or `MAX_SUBFOLDERS_EXAMINED` is reached, and add a unit test with >256 empty `.devcontainer/*` subfolders confirming the scan is bounded.

---

### M-3: `:Trust` workflow dead-end from subdirectories or symlinks

- **Severity:** Medium
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L36-L37) (`TRUST_NOTE`)
  - [trust.rs](file:///workspaces/guru/src/core/editor/trust.rs#L379-L415) (`Editor::trust_target`)
- **Impact:** After a user declines trust (or marks a folder untrusted) and later runs `:Container detect` → `s`, the prompt shows `"Starting the devcontainer needs a trusted folder."` without telling them how to trust it — and even if they run `:Trust` directly, it can trust the wrong directory, leaving `:Container detect` → `s` stuck returning `TRUST_NOTE`.
- **Root Cause:**
  1. `TRUST_NOTE` (`"Starting the devcontainer needs a trusted folder."`) does not mention `:Trust`.
  2. `Editor::trust_target(None)` ([trust.rs](file:///workspaces/guru/src/core/editor/trust.rs#L379-L415)) checks the current file's project config, LSP root, Git repo root, and working directory, but never consults the last discovered canonical devcontainer root. When invoked from a subdirectory or through a symlinked working directory, `:Trust` records the decision under the subdirectory or symlink path rather than the canonical `project.root()` that `devcontainer_start` requires.
- **Recommended Fix:**
  - Update `TRUST_NOTE` to hint at `:Trust` (e.g., naming `:Trust` for the project folder) and verify any affected UI snapshots.
  - Have `Editor::trust_target(None)` consult the active/last discovered canonical devcontainer root when applicable (or document and support `:Trust <root>` explicitly in `TRUST_NOTE`).

---

### L-1: Startup tab reuse and state-load edge cases

- **Severity:** Low
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L531-L541) (`startup_tab_reusable`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/editor/devcontainer.rs#L182-L200) (`devcontainer_state_loaded`)
- **Details:**
  1. `startup_tab_reusable()` checks `self.tab.windows.is_empty()` and that the current buffer is an unnamed, empty, unmodified `Scratch` buffer with an empty undo tree, but omits `self.tab.cwd.is_none() && self.window.cwd().is_none()`. If the user runs `:tcd` or `:lcd` while the devcontainer is starting, reusing that tab overwrites their explicit tab/window working directory.
  2. `devcontainer_state_loaded()` does not check `self.remote.container_log.is_none() && self.remote.container_up_waiting.is_none()`, so starting with `+Container up` while `[container] detect = "always"` is set can launch background discovery alongside an already requested container start.
- **Recommended Fix:** Add `self.tab.cwd.is_none() && self.window.cwd().is_none()` to `startup_tab_reusable()`, and guard `devcontainer_state_loaded()` against `self.remote.container_log.is_some() || self.remote.container_up_waiting.is_some()`.

---

### L-2: `MemoryEnv::resolve` masks symlink-loop errors as `NotFound`

- **Severity:** Low
- **Locations:** [memory_env.rs](file:///workspaces/guru/src/testing/memory_env.rs#L188-L224) (`MemoryEnv::resolve`)
- **Impact:** Unit tests using `MemoryEnv` cannot exercise `find_devcontainer`'s `EnvErrorKind::SymlinkLoop` error-propagation branch accurately, because symlink loops behave as missing paths in the fake.
- **Root Cause:** When `hops > MAX_SYMLINKS`, `MemoryEnv::resolve` returns `None`, which callers (`canonicalize` / `stat`) map to `EnvErrorKind::NotFound` instead of `EnvErrorKind::SymlinkLoop`.
- **Recommended Fix:** Have `MemoryEnv::resolve` return a `Result<Vec<u8>, EnvErrorKind>` (distinguishing `SymlinkLoop` from `NotFound`), and add a `MemoryEnv` test confirming `find_devcontainer` propagates `SymlinkLoop` rather than silently skipping the candidate.

---

## 4. Architecture, Error Handling, Concurrency, and Security Strengths

The overall quality of `b07cd928` is high and aligns closely with [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md):

1. **All 5 Phase P1 review findings cleanly resolved:**
   - `cut_name()` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L224-L242)) trims before and after grapheme truncation and enforces both postconditions with `#[ensures]`.
   - `within()` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L485-L492)) pairs `covers(root, path)` with `!has_parent_component(path)`, eliminating `..` traversal acceptance.
   - `strip_jsonc()` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L109-L119)) tracks `after_value` so lone/leading commas in `{,}` and `[1,,]` remain for `serde_json` to reject.
   - `NameValueVisitor` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L281-L343)) skips non-string `name` values with `IgnoredAny` without allocating a `serde_json::Value` DOM.
   - Leading UTF-8 BOM stripping ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L89)) and CR-terminated `//` comments keep error columns aligned with guru's buffer and the Dev Containers CLI parser.
2. **Pre-trust isolation and ownership enforcement:** `find_devcontainer()` ([devcontainer.rs](file:///workspaces/guru/src/files/devcontainer.rs#L47-L80)) stops at `/`, `home`, directories not owned by `uid` (including unknown owner), and world-writable directories (`mode & 0o002 != 0`), keeping all candidate paths canonical and inside `root`. It never executes external commands before explicit user confirmation and folder trust.
3. **Config trust boundary preserved:** `[container] detect` is rejected in project configuration, preventing an untrusted repo from overriding `detect` to force prompts.
4. **Safe defaults and terminal safety:** `"Do nothing"` is the default prompt choice, and untrusted configuration names and paths pass through `make_visible()` before rendering (verified by the 4 `insta` snapshots, including `devcontainer_offer_with_control_characters.snap`).
5. **Non-blocking IPC and full-queue handling:** `FindDevcontainer` and `FindProjectConfig` replies are delivered without dropping silently or blocking the UI event loop.
6. **Contracts and release-mode safety:** `DevcontainerOffer` invariants and `workspace_in_container()` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L565-L598)) guard preconditions with `contracts` in debug/test builds and fail closed with `violation::report` in release builds (verified by `release_contracts`: 15/15 passed).
