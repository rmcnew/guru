# Code Review: More Agents Implementation

- **Commit Reviewed:** `85f6acdfd2042b67d20ceff2449739e5f2d4779a85d3db3941da7844611cf1de` (`More agents implementation`) — 35 files changed (+5,532 / −395 lines)
- **Branch:** `more-agents` (`HEAD` at `85f6acdf`; builds directly on PR #25 `f585b8ab`, `Fix SSH variables` / Phase P3)
- **Author:** Richard Scott McNew
- **Date:** 2027-01-01
- **Reference Specifications:**
  - [more-agents_2027-01-01.md](file:///workspaces/guru/plans/more-agents_2027-01-01.md) (including [Responses to the Review](file:///workspaces/guru/plans/more-agents_2027-01-01.md#responses-to-the-review))
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md) (§16 AI agent pane, §17.2 configuration, §21 security model, §26 risks, D34 contracts)
  - [agent-protection_2026-12-31.md](file:///workspaces/guru/designs/completed/agent-protection_2026-12-31.md)
  - [security_review_2026-12-25.md](file:///workspaces/guru/designs/completed/security_review_2026-12-25.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md)

---

## 1. Executive Summary

Commit `85f6acdf` implements **Phases P2, P4, P5, P6, and P7** of [more-agents_2027-01-01.md](file:///workspaces/guru/plans/more-agents_2027-01-01.md) (with Phase P3 — SSH environment variables off `argv` — already landed in parent commit `f585b8ab`):

- **No default agent (P2):** Removes `DEFAULT_AGENT`; `:Agent new` without a name errors with the available agents; `:Agent agents`, `<Leader>an`, and `:Agent toggle` without a session open `PickerSource::Agents` after verifying a non-local working directory.
- **Configuration & OpenRouter gateway (P4):** Adds [gateway.rs](file:///workspaces/guru/src/core/agent/gateway.rs) and [gateways.rs](file:///workspaces/guru/src/config/gateways.rs), key-by-key environment merging (preserving empty values such as `ANTHROPIC_API_KEY = ""`), `preset`, `sign_in`, `gateway`, `model`, `GatewayUse::key_set`, and `[gateways]` restriction in [project.rs](file:///workspaces/guru/src/config/project.rs).
- **Presets & signing in (P5):** Adds presets for `codex`, `copilot`, `kimi`, and `openrouter` alongside `antigravity` and `claude`; keeps `AgentInfo::auth_methods`; adds `sign_in` to `Question::SignIn`; adds `:Agent login`; routes post-sign-in via `AfterSignIn::{Open, Restart}` only on exit status `0`.
- **Several agents in one project (P6):** Adds `TabPage::agent_shown`, `:Agent show {name}` (number-first precedence), `agent_headers()` across all sessions on every event, out-of-sight turn completion notices, overlapping-turn notes, per-session `EditState::agent_changed` (`AgentChange { session, revision }`) with `blocked` write serialization, `FileRecord::later` cross-session overwrite tracking, and session-qualified review tab pages.
- **Docs & tests (P7):** Updates [agent.md](file:///workspaces/guru/runtime/doc/agent.md), [map.md](file:///workspaces/guru/runtime/doc/map.md), [README.md](file:///workspaces/guru/README.md), [AGENTS.md](file:///workspaces/guru/AGENTS.md), and [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md); adds 47+ editor tests, 4 ACP service tests, 2 PTY end-to-end tests, a hostile-name picker snapshot, fuzz seeds, and a release-contract test.

All mandatory tooling checks pass (`0` warnings, `0` `unsafe`, `0` `.unwrap()`/`.expect()`/`panic!`, `0` new dependencies, `0` audit advisories), and every plan-review item from 2027-01-01 was faithfully addressed. The review found **0 Critical**, **0 High**, **4 Medium**, and **4 Low** issues:

| # | Severity | Finding |
|---|----------|---------|
| [M-1](#m-1-questionkeep-and-agent_restore_now-bypass-agent_other_save_pending-and-mislabeled-keep-note) | Medium | Answering `Question::Keep` with `(A)gent's` and rejecting a turn via `agent_restore_now` bypass `agent_other_save_pending`, allowing buffer mutation while another session's save is in flight; keeping another session's changes logs `"you kept your unsaved changes"` |
| [M-2](#m-2-untrusted-authmethoddescription-and-local-mirror-path-omit-make_visible) | Medium | `Question::SignIn` appends untrusted `method.description` without `make_visible` (allowing newline/prompt-line spoofing); `Question::Keep`'s local path and `agent_terminal_sign_in`'s transcript note also omit `make_visible` |
| [M-3](#m-3-new-presets-shipped-ahead-of-p0-terms-sign-off-and-p1-live-binary-verification) | Medium | Presets for `codex`, `copilot`, `kimi`, and `openrouter` are live in `presets()` before P0 maintainer terms approval and P1 live checks against the real CLIs have been completed |
| [M-4](#m-4-whitespace-only-api_key-and-model-values-pass-configuration-validation) | Medium | `parse_gateways` accepts whitespace-only or whitespace-padded `api_key` values (setting `key_set = true`), and `parse_agents` accepts whitespace-only `model` values |
| [L-1](#l-1-stale-agent-new-hint-when-no-session-is-active) | Low | `ex_agent`'s no-session error still says `":Agent new starts one"` even though `:Agent new` without an agent name is now an error |
| [L-2](#l-2-unread-mirrorsession-field-in-agent_editrs) | Low | `Mirror::session` in `src/core/editor/agent_edit.rs` is written on insert but never consulted by save/mirror completion logic |
| [L-3](#l-3-config-error-spans-point-to-table-header-rather-than-offending-key-line) | Low | `config/gateways.rs` (matching `config/agents.rs`) reports field errors at the table's opening line rather than the key's line |
| [L-4](#l-4-agent_review_tab-deduplicates-solely-by-sanitized-display-name) | Low | `agent_review_tab` matches open review tabs by `display_name()` string rather than `(SessionId, u64, Location)`, creating a minor collision edge case for paths that sanitize identically |

---

## 2. Verification & Plan Compliance Matrix

### 2.1 Verification Commands Run on `85f6acdf`

| Check | Result | Details |
|-------|--------|---------|
| `cargo fmt -- --check` | PASS | Clean formatting |
| `cargo clippy --locked --all-targets --all-features -- -D warnings -D clippy::unwrap_used -D clippy::expect_used` | PASS | 0 warnings |
| `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features` | PASS | 0 warnings |
| `cargo test --locked --doc --all-features` | PASS | 192 passed; 0 failed; 1 ignored |
| `cargo test --release --locked --all-features --test release_contracts` | PASS | 16 passed; 0 failed (including `an_empty_gateway_key_gives_no_variables_and_is_logged`) |
| `cargo tree --locked -i crossterm -e normal` | PASS | Single `crossterm v0.29.0`; 0 new dependencies |
| `cargo audit --no-fetch` | PASS | 1,729 advisories, 414 dependencies, 0 vulnerabilities |
| Static scan of all 21 touched production `.rs` files (non-test code) | PASS | 0 `unsafe`, 0 `.unwrap()`/`.expect()`, 0 `panic!`/`todo!`/`unimplemented!`/`unreachable!`, 0 `#[allow(...)]` |
| `umask 0022 && INSTA_UPDATE=no cargo test --locked --all-targets --all-features --no-fail-fast` | PASS* | All feature and integration suites pass: `cli` (4), `diff_vim` (1), `editing` (4), `error_types` (2), `file_changes` (20), `fuzz` (15), `layering` (13), `lsp_servers` (1 + 3 ignored), `pty` (35 + 2 ignored), `remote` (1 + 22 ignored), `remote_matrix` (8), `themes` (4), `vim_themes` (5), `benches/baseline.rs` (all run). Lib unit tests: 1,975 passed / 1 failed (`env::hostpath::tests::a_replacement_keeps_the_files_group`, pre-existing sandbox userns `EINVAL`); `env_conformance`: 9 passed / 1 failed (`local_read_only_follows_the_users_write_access`, pre-existing sandbox userns). |

### 2.2 Plan Phase Coverage

| Phase | Scope | Status |
|-------|-------|--------|
| P0 | Maintainer decisions and provider terms sign-off | Pending maintainer sign-off (terms researched and recorded in §4.5; see [M-3](#m-3-new-presets-shipped-ahead-of-p0-terms-sign-off-and-p1-live-binary-verification)) |
| P1 | Live checks against real `codex-acp`, `copilot`, `kimi`, and OpenRouter CLIs | Pending live run (see [M-3](#m-3-new-presets-shipped-ahead-of-p0-terms-sign-off-and-p1-live-binary-verification)) |
| P2 | No default agent, `:Agent agents`, picker, `<Leader>an` | Complete and verified |
| P3 | SSH environment variables off `argv` | Complete in parent commit `f585b8ab` |
| P4 | Key-by-key env merge, `preset`, `sign_in`, `[gateways.openrouter]`, `gateway`, `model` | Complete — see [M-4](#m-4-whitespace-only-api_key-and-model-values-pass-configuration-validation) |
| P5 | New presets, `AuthRequired` with `sign_in`, `:Agent login`, exit-status gating | Complete — see [M-2](#m-2-untrusted-authmethoddescription-and-local-mirror-path-omit-make_visible), [M-3](#m-3-new-presets-shipped-ahead-of-p0-terms-sign-off-and-p1-live-binary-verification) |
| P6 | Per-tab sessions, `:Agent show {name}`, headers, out-of-sight notices, overlaps, per-session edits & review tabs | Complete — see [M-1](#m-1-questionkeep-and-agent_restore_now-bypass-agent_other_save_pending-and-mislabeled-keep-note) |
| P7 | Docs (`agent.md`, `map.md`, `README.md`, `AGENTS.md`, design §16/§17/§26) | Complete (awaiting P0/P1 completion before moving plan to `plans/completed/`) |

---

## 3. Detailed Findings

### M-1: `Question::Keep` and `agent_restore_now` bypass `agent_other_save_pending` (and mislabeled keep note)

- **Severity:** Medium
- **Locations:**
  - [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1683-L1701) (`Question::Keep` answer handler)
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L482-L498) (`agent_write` serialization gate)
  - [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L1249-L1275) (`agent_restore_now`)
- **Impact:** Under concurrent two-agent editing on the same file, either confirming `(A)gent's` on a waiting `Question::Keep` prompt or running `:Agent reject` on session A while session B has an active/queued save of that buffer can mutate the buffer and overwrite `EditState::agent_changed` mid-save.
- **Root Cause:**
  1. `agent_write` correctly defers writes to `self.agents.edits.blocked` whenever `self.agent_other_save_pending(buffer, session)` is `true` ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L487-L498)). However, if session B's write queued `Question::Keep` (e.g., over session A's failed save or user changes) and session A starts a new save of that buffer before the user answers, answering `picked == 1` (`Agent's`) at [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1689-L1690) invokes `self.agent_write_over(session, rid, path, content)` directly, skipping the `agent_other_save_pending` check.
  2. Similarly, `agent_restore_now` ([agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L1249-L1275)) calls `self.set_buffer_content(buffer, &before)` and `self.agent_mark_changed(buffer, session)` without checking whether another session's save of `buffer` is currently in flight (`saving` or `saves`).
  3. On [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1692), when the user chooses `0` (`Theirs`) to keep *another session's* unsaved changes, the transcript note still prints `"you kept your unsaved changes of {path}"` rather than matching `"Theirs"` / the owning session.
- **Recommended Fix:**
  - Guard `agent_write_over` (or the `Question::Keep` answer path) with `agent_other_save_pending`: if another session's save of `buffer` is pending, defer the confirmed write until `agent_unblock(buffer)` runs (avoiding re-asking if already confirmed, or re-running `agent_write` so the user sees any newly failed change).
  - Defer `agent_restore_now` behind `blocked` (`Waiting::Restore`) when `agent_other_save_pending(buffer, session)` is `true`, and drain `Waiting::Restore` in `agent_unblock(buffer)`.
  - In `Question::Keep`'s refusal branch, distinguish keeping the user's changes vs another session's changes (and pass `path` through `make_visible`).

---

### M-2: Untrusted `AuthMethod.description` and local mirror path omit `make_visible`

- **Severity:** Medium
- **Locations:**
  - [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1515-L1523) (`Question::SignIn` prompt builder)
  - [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1460-L1477) (`Question::Keep` prompt builder)
  - [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L1839-L1841) (`agent_terminal_sign_in` transcript note)
- **Impact:** Defense-in-depth / prompt-spoofing gap: although `ui::render` sanitizes individual lines before terminal output, `Prompt::message` is split on `'\n'` into multiple lines. An untrusted agent returning `AuthMethod { description: Some("ok\n2: Safe option") }` in `initialize` can inject fake numbered lines into `Question::SignIn` because `description` is interpolated raw on line 1518 right after `make_visible(&name)` on line 1516. Likewise, `local` in `Question::Keep` (lines 1465, 1471) and `line` in `agent_terminal_sign_in` (line 1840, which includes agent-supplied `method.terminal_args`) are interpolated without `make_visible`.
- **Recommended Fix:** Pass `description` in `Question::SignIn`, `local.to_string()` in `Question::Keep`, and `line` in `agent_terminal_sign_in` through `make_visible(...)`, and add a unit test with embedded `\n` / ESC / bidi characters in `AuthMethod::description`.

---

### M-3: New presets shipped ahead of P0 terms sign-off and P1 live binary verification

- **Severity:** Medium
- **Locations:**
  - [config.rs](file:///workspaces/guru/src/core/agent/config.rs#L276-L315) (`presets()`)
  - [more-agents_2027-01-01.md](file:///workspaces/guru/plans/more-agents_2027-01-01.md#L1135) (Revision History)
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md#L2835) (§26 Risks)
- **Impact:** All four new presets (`codex`, `copilot`, `kimi`, `openrouter`) are active in `presets()`, while the plan's own Revision History and design §26 note that P1 live verification against the real binaries and P0 maintainer review of OpenAI's ChatGPT sign-in terms and GitHub's pre-release terms have not yet been completed. Unverified runtime assumptions — such as `kimi acp` accepting ACP v1, `codex-acp` honoring `codex login --device-auth` + `NO_BROWSER=1`, and `claude-agent-acp` honoring `ANTHROPIC_BASE_URL` + `ANTHROPIC_AUTH_TOKEN` + empty `ANTHROPIC_API_KEY` — remain untested against the real CLIs.
- **Recommended Fix:** Complete P0 maintainer terms sign-off and P1 live verification in the devcontainer (recording tested CLI versions, protocol v1 compatibility, credential file permissions, and OpenRouter variable pass-through) before merging `more-agents` to `main` or publishing a release.

---

### M-4: Whitespace-only `api_key` and `model` values pass configuration validation

- **Severity:** Medium
- **Locations:**
  - [gateways.rs](file:///workspaces/guru/src/config/gateways.rs#L91-L101) (`parse_gateways`)
  - [agents.rs](file:///workspaces/guru/src/config/agents.rs#L252-L263) (`agent()` `model` check)
- **Impact:**
  - `parse_gateways` accepts `api_key = "   "` or `" sk-or-v1-abc "` because spaces are not control characters. A blank key sets `GatewayUse::key_set = true`, bypassing `:Agent new`'s missing-key refusal and failing later with an opaque HTTP/auth error inside the agent; leading/trailing whitespace in an HTTP `Bearer` token similarly breaks authentication silently.
  - `parse_agents` accepts `model = "   "` for the same reason.
- **Recommended Fix:** Reject any whitespace in `api_key` (`!key.is_empty() && !key.chars().any(|c| c.is_control() || c.is_whitespace())`) and require `!s.trim().is_empty()` (and no control characters) for `model`, keeping error messages free of the rejected value.

---

### L-1: Stale `:Agent new` hint when no session is active

- **Severity:** Low
- **Location:** [agent.rs](file:///workspaces/guru/src/core/editor/agent.rs#L2247-L2252) (`ex_agent`)
- **Details:** When no session is targeted, `need` reports `"guru: no agent session; :Agent new starts one"`, even though `:Agent new` without an argument is now an error (`:Agent new needs an agent: ...`). Update the hint to `":Agent agents or :Agent new {name} starts one"` (or `":Agent agents picks one"`).

---

### L-2: Unread `Mirror::session` field in `agent_edit.rs`

- **Severity:** Low
- **Location:** [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L168-L178), [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L395-L445)
- **Details:** `Mirror::session` is populated in `agent_follow_mirror` (line 319) but never read in runtime logic (only via derived `Debug`/`PartialEq`). Either remove the unread field or use it in `agent_mirrors_saved` (e.g., removing `agent_changed` for `mirror.local` only when `self.agent_owner(mirror.local) == Some(mirror.session)`).

---

### L-3: Config error spans point to table header rather than offending key line

- **Severity:** Low
- **Location:** [gateways.rs](file:///workspaces/guru/src/config/gateways.rs#L71-L101), [agents.rs](file:///workspaces/guru/src/config/agents.rs#L64-L85)
- **Details:** `parse_gateways` passes the `[gateways.<name>]` table span to `invalid(...)` for field errors such as `api_key` or unknown fields, reporting line 1 (the table header) rather than the key's line. This matches the pre-existing `config/agents.rs` convention; using `Spanned` values per field would make multi-line tables easier to debug.

---

### L-4: `agent_review_tab` deduplicates solely by sanitized display name

- **Severity:** Low
- **Location:** [agent_edit.rs](file:///workspaces/guru/src/core/editor/agent_edit.rs#L990-L1039)
- **Details:** `agent_review_tab` reuses an open review tab by matching `BufferKind::DiffBase` and `b.display_name() == name`. In the rare case where two files in the same turn differ only in a control character vs its visible form (e.g., literal `^I` vs a tab byte), both produce the same `make_visible` name and would share a tab lookup. Acceptable in practice, and `make_visible` protects the tab title cleanly.

---

## 4. Architecture, Error Handling, Concurrency, and Security Strengths

1. **Full follow-through on prior plan review:** All 8 findings from the 2027-01-01 plan review (including SSH secret delivery off `argv` in parent commit `f585b8ab`, non-zero sign-in exit handling, `AfterSignIn` split, per-session `AgentChange { session, revision }` + bind-mount mirror ownership + `blocked` write serialization, `GatewayUse::key_set` without exposing keys to `Editor` displays, `file_name()` path preservation for preset overrides, `agent_headers()` refresh across all sessions, and empty-string env-var tests) are implemented cleanly and backed by targeted regression tests.
2. **Strong secret hygiene:** `GatewaysConfig`'s and `AgentConfig`'s `Debug` implementations redact all secret values; `config/gateways.rs` parses into `Spanned<toml::Value>` first so even type errors on `gateways = "sk-or-..."` never echo secret values in `ConfigError`; `[gateways]` is blocked in `config/project.rs` (`RESTRICTED_SECTIONS`) while preserving user gateway keys across merged project configs.
3. **Host-boundary enforcement intact:** `agent_pick` calls `agent_root()` before opening `PickerSource::Agents`, so a local working directory is refused immediately before any picker or session is created; `sign_in` runs exclusively through `start_agent_shell` (`ShellOrigin::AgentSignIn(AgentHost)`), keeping all sign-in execution off the local machine and withholding `[agents.<name>].environment` on `ssh -t`.
4. **Contracts & release-mode safety:** `gateway::variables` enforces `requires(!key.is_empty())` in debug/test builds and fails closed with `violation::report` + empty `Vec` in release builds (verified by `release_contracts`: 16/16 passed); `AgentsConfig::new` verifies `holds_gateway_variables` for configured keys while remaining valid under `AgentsConfig::default()`.
5. **Comprehensive test suite:** Strong unit, config, editor, ACP service, container env (`an_empty_variable_reaches_the_process_set_and_empty`), snapshot (`agent_picker_hostile_names.snap`), fuzz, release-contract, and PTY end-to-end coverage without requiring live accounts or network access.
