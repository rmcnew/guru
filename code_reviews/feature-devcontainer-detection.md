# Code Review: Devcontainer Detection — Phase P1 (`core::devcontainer`)

- **Commit Reviewed:** `c1374bd0a8e04b7dfb4a4b7e68b49f621611781c55212e2b0b7e39135c189c83` (`devcontainer detection implementation`) — 8 files changed (+931 / −7 lines)
- **Branch:** `devcontainer-detection` (`HEAD` at `c1374bd`)
- **Reference Specifications:**
  - [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) (§5.3, §5.5, §5.7–§5.9, §6, §8 Phase P1, §11 D8, §15)
  - [initial_design_2026-12-13.md](file:///workspaces/guru/designs/completed/initial_design_2026-12-13.md) (§4.2 layering, §10.4 containers, §21 security model, D34 contracts)
  - [security_review_2026-12-25.md](file:///workspaces/guru/designs/completed/security_review_2026-12-25.md)
  - [AGENTS.md](file:///workspaces/guru/AGENTS.md) and [rust-instructions.md](file:///workspaces/guru/rust-instructions.md)

---

## 1. Executive Summary

Commit `c1374bd` implements **Phase P1** of the four-phase plan in [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) §8 (whose revision history concludes *"The plan is ready for P1"*):

- **Pure core module ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs), exported via [core/mod.rs](file:///workspaces/guru/src/core/mod.rs)):** `NAME_LIMIT` (`60`), `DevcontainerParseError`, `parse_config_name` with a custom zero-dependency JSONC stripper (`strip_jsonc`), `DevcontainerConfig`, `DevcontainerProject`, `DetectMode`, and `workspace_in_container`, guarded by `contracts` preconditions/postconditions and release-mode `core::violation::report` fallbacks.
- **Error wiring & docs:** Registered `Error::Devcontainer(#[from] DevcontainerParseError)` in [error.rs](file:///workspaces/guru/src/error.rs#L107) and updated [lib.rs](file:///workspaces/guru/src/lib.rs#L42) (`serde_json` dependency table), [AGENTS.md](file:///workspaces/guru/AGENTS.md#L188) (§3 module list), and minor P1 wording in [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md).
- **Fuzz & release-contract tests:** Added `fuzz_devcontainer_json` in [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L461-L473) and `devcontainer_paths_outside_the_project_are_refused_and_logged` in [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs#L255-L290).

> [!NOTE]
> **Scope note (Phase P1 of P1–P4):** Despite the commit message `devcontainer detection implementation`, this commit covers **Phase P1 only**. Phases **P2** (`FileStat::owner`, `MemoryEnv::set_owner`, `src/files/devcontainer.rs`, `Effect::FindDevcontainer` / `ServiceMessage::DevcontainerFound`, `[container] detect`, inside-container check), **P3** (`src/core/editor/devcontainer.rs`, prompt/picker flow, `:Container detect` and completion, tab reuse, subdirectory fallback), and **P4** (`tests/pty.rs`, `tests/remote.rs`, startup measurement, `runtime/doc/remote.md`, `README.md`) remain unimplemented for subsequent commits/PRs.

All mandatory verification checks in [AGENTS.md](file:///workspaces/guru/AGENTS.md) §15 pass on `c1374bd`, along with `release_contracts` and the single-`crossterm` check (**1,688** library unit tests, **95** integration tests, **180** doctests, and **11** release-contract tests, with **0 warnings**, **0 `unsafe`**, **0 `.unwrap()`/`.expect()`/`panic!`**, and **0 new dependencies**).

The review found **0 Critical**, **1 High**, **3 Medium**, and **1 Low** issues:

| # | Severity | Finding |
|---|----------|---------|
| [H-1](#h-1-cut_name-checks-blankness-before-truncating-at-name_limit-violating-its-contract-and-fuzz_devcontainer_json) | High | `cut_name` checks `name.trim().is_empty()` before truncating at `NAME_LIMIT` (`60`), returning a blank 60-space string and violating `fuzz_devcontainer_json`'s `!name.trim().is_empty()` assertion (masked by a 60-char whole-JSON cap in the fuzz strategy) |
| [M-1](#m-1-devcontainerprojectnew-relies-on-covers-without-rejecting--path-components) | Medium | `DevcontainerProject::new` relies solely on `covers(&root, ...)`, a byte-prefix check that accepts `..` traversal paths such as `/src/app/.devcontainer/../../../etc/devcontainer.json` in both debug and release builds |
| [M-2](#m-2-strip_jsonc-accepts-invalid-leadinglone-commas-in--and-) | Medium | `strip_jsonc` blanks lone/leading commas in `{,}` and `[,]`, accepting invalid JSONC as valid empty objects or arrays instead of returning `DevcontainerParseError::Syntax` |
| [M-3](#m-3-namevisitor-deserializes-name-into-serde_jsonvalue-causing-dom-allocation-and-asymmetric-errors) | Medium | `NameVisitor` deserializes `"name"` into `serde_json::Value`, causing >16× DOM heap amplification on non-string `"name"` payloads and rejecting valid JSON with out-of-range numbers (`[1e999]`) or deep arrays |
| [L-1](#l-1-cr-only-comments-and-line-1-bom-byte-column-offset-in-strip_jsonc) | Low | `strip_jsonc` terminates `//` comments only at `\n` (not CR-only `\r`, which `blank()` preserves), and line-1 error columns include the 3 stripped UTF-8 BOM bytes |

---

## 2. Verification & Plan Compliance Matrix

### 2.1 Mandatory Verification Commands ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §15)

All commands ran on `c1374bd` in the devcontainer.

| Check | Command | Result |
|-------|---------|--------|
| Formatting | `cargo fmt -- --check` | **PASS** |
| Clippy (`unwrap_used` & `expect_used` denied) | `cargo clippy --locked --all-targets --all-features -- -D warnings -D clippy::unwrap_used -D clippy::expect_used` | **PASS** (0 warnings) |
| Rustdoc (`-D warnings`) | `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features` | **PASS** (0 warnings) |
| Doctests | `cargo test --locked --doc --all-features` | **PASS** (`180 passed; 0 failed; 1 ignored`, including all 5 doctests in `core::devcontainer`) |
| Full test suite (all targets & features) | `INSTA_UPDATE=no cargo test --locked --all-targets --all-features` | **PASS** (**1,688** lib unit tests, **4** `cli`, **1** `diff_vim`, **3** `editing`, **8** `env_conformance`, **2** `error_types`, **20** `file_changes`, **13** `fuzz`, **7** `layering`, **1** default `lsp_servers` + 3 ignored, **29** `pty` + 2 ignored, **16** ignored `remote`, **7** `remote_matrix`, and `benches/baseline.rs` = **1,783 passed; 0 failed; 21 ignored**) |
| Release contracts (`D34`) | `cargo test --release --locked --test release_contracts` | **PASS** (`11 passed; 0 failed`, including `devcontainer_paths_outside_the_project_are_refused_and_logged` and `the_release_binary_holds_no_contract_checks`) |
| Single `crossterm` check | `cargo tree --locked -i crossterm -e normal` / `cargo tree --locked --duplicates -e normal` | **PASS** (single `crossterm v0.29.0`; no new dependencies added) |
| Vulnerability audit | `cargo audit --no-fetch` (1,695 advisories, 414 dependencies) | **PASS** (0 vulnerabilities, 0 warnings) |
| Production code scan (`src/core/devcontainer.rs`, 497 lines before `#[cfg(test)]`) | Automated regex scan | **PASS** (0 `unsafe`, 0 `unwrap`/`expect`/`panic!`/`unreachable!`/`todo!`/`unimplemented!`, 0 `#[allow]`, 0 unchecked `[i]` indexing) |

### 2.2 Phase Coverage Against [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) §8

| Phase | Planned Scope | Status on `c1374bd` |
|-------|---------------|---------------------|
| **P1** | Pure `core::devcontainer`, `DevcontainerParseError` wiring, unit tests, release-contract tests, `fuzz_devcontainer_json` | **Implemented** — all planned files and tests are present; see [H-1](#h-1-cut_name-checks-blankness-before-truncating-at-name_limit-violating-its-contract-and-fuzz_devcontainer_json)–[L-1](#l-1-cr-only-comments-and-line-1-bom-byte-column-offset-in-strip_jsonc) below |
| **P2** | `FileStat::owner`, `MemoryEnv::set_owner`, `src/files/devcontainer.rs`, `Effect::FindDevcontainer` / `ServiceMessage::DevcontainerFound`, full-queue reply fix, `[container] detect`, inside-container check | Not yet implemented |
| **P3** | `src/core/editor/devcontainer.rs`, offer gate, prompt/picker flow, `:Container detect` and completion, tab reuse, subdirectory fallback | Not yet implemented |
| **P4** | `tests/pty.rs`, `tests/remote.rs` reuse tests, startup measurement, `runtime/doc/remote.md`, `README.md` | Not yet implemented |

---

## 3. Detailed Findings

### H-1: `cut_name` checks blankness before truncating at `NAME_LIMIT`, violating its contract and `fuzz_devcontainer_json`

- **Severity:** High (Postcondition violation / latent CI fuzz failure)
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L55-L61) and [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L84-L92) (`parse_config_name`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L203-L214) (`cut_name`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L282-L293) (`DevcontainerConfig::new`)
  - [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L128-L136) (`text_of`), [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L179-L187) (`DEVCONTAINER`), and [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L461-L473) (`fuzz_devcontainer_json`)
- **Problem:**
  In `cut_name`:
  ```rust
  fn cut_name(mut name: String) -> Option<String> {
      if name.trim().is_empty() {
          return None;
      }
      if let Some((end, _)) = name.grapheme_indices(true).nth(NAME_LIMIT) {
          // A grapheme cluster starts at a character boundary, so this always cuts.
          if name.is_char_boundary(end) {
              name.truncate(end);
          }
      }
      Some(name)
  }
  ```
  For any name consisting of at least `NAME_LIMIT` (`60`) leading whitespace grapheme clusters followed by non-whitespace text — for example:
  ```rust
  let text = format!(r#"{{"name": "{}Rust"}}"#, " ".repeat(60));
  parse_config_name(&text)
  ```
  or `DevcontainerConfig::new(path, Some(format!("{}Rust", " ".repeat(60))))`:
  1. `name.trim().is_empty()` is `false` because `"Rust"` follows the 60 spaces.
  2. `name.truncate(end)` cuts at grapheme index `60`, discarding `"Rust"`.
  3. `cut_name` returns `Some(" ".repeat(60))` — a **completely blank 60-space string**.

  This causes three problems:
  1. Violates the documented contract of `parse_config_name` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L58): *"The name is `None` when it is missing, not a string, or blank"*) and `DevcontainerConfig::new` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L283): *"A blank name is no name"*).
  2. Directly violates the property assertion in [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L470): `prop_assert!(!name.trim().is_empty());`. Under higher proptest case counts (such as `.github/workflows/fuzz.yml`) or unlucky seeds, `fuzz_devcontainer_json` will fail.
  3. In Phase P3, the prompt and configuration picker would display a blank 60-space name instead of treating the configuration as unnamed (`None`).

- **Why `fuzz_devcontainer_json` missed it:**
  In [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L463), `text_of("{}[]\",:/*\\ \n\tname01e\u{FEFF}\u{301}", 60)` uses `proptest::collection::vec(pick, 0..max)` ([fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L134)), capping the **entire JSON document** at `59` `char`s. Because `{"name":""}` consumes 11 characters of framing, the `"name"` value generated by that strategy has at most **48 characters** and **never reaches `NAME_LIMIT` (`60`)**. The other arm, `damaged(DEVCONTAINER.as_bytes().to_vec(), 10)`, starts from `"Rust \"stable\" é"` (15 grapheme clusters) across a multi-line JSONC seed with at most 10 mutations, so it almost never produces a 60-grapheme `"name"`.

- **Recommended Fix:**
  - Re-check `if name.trim().is_empty() { return None; }` **after** truncating (or trim surrounding whitespace before truncating so leading spaces in `"   Rust"` do not consume the 60-grapheme budget), and consider adding a postcondition contract `#[ensures(ret.as_ref().is_none_or(|s| !s.trim().is_empty() && s.graphemes(true).count() <= NAME_LIMIT))]` on `cut_name` / `DevcontainerConfig::new`.
  - Raise `text_of`'s `max` in `fuzz_devcontainer_json` ([fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L463)) from `60` to `160` so generated JSON documents regularly exercise `> NAME_LIMIT` truncation.
  - Add unit tests for `format!(r#"{{"name": "{}Rust"}}"#, " ".repeat(NAME_LIMIT))` in both `parse_config_name` and `DevcontainerConfig::new`.

---

### M-1: `DevcontainerProject::new` relies on `covers` without rejecting `..` path components

- **Severity:** Medium (Security / module-boundary confinement bypass)
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L332-L370) (`DevcontainerProject::new`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L468-L497) (`workspace_in_container`)
  - [trust.rs](file:///workspaces/guru/src/core/trust.rs#L109-L114) (`covers`)
  - [location.rs](file:///workspaces/guru/src/core/location.rs#L524-L534) (`EnvPath::new`)
  - [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs#L255-L290) (`devcontainer_paths_outside_the_project_are_refused_and_logged`)
- **Problem:**
  `covers(root, path)` in [trust.rs](file:///workspaces/guru/src/core/trust.rs#L109-L114) performs a byte-prefix comparison at a `/` boundary; it does **not** normalize paths or reject `..` components, and `EnvPath::new` ([location.rs](file:///workspaces/guru/src/core/location.rs#L524-L534)) checks only a leading `/` and absence of NUL bytes.

  Consequently, both `covers("/src/app", "/src/app/.devcontainer/../../../etc/devcontainer.json")` and `covers("/src/app", "/src/app/a/../../etc")` return `true`. `workspace_in_container` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L483), tested at [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L814)) already explicitly guards against `b".."` in the relative suffix below `root` because `covers(root, start)` lets `"/src/app/a/../../etc"` through.

  However, `DevcontainerProject::new` — whose rustdoc ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L301-L303), [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L334-L336)) and plan §5.8 promise that paths are canonical and inside `root` *"so that no configuration outside the project is offered"* — checks only `covers(&root, &start)` and `covers(&root, c.path())`. Thus:
  ```rust
  DevcontainerProject::new(
      EnvPath::new("/src/app")?,
      EnvPath::new("/src/app")?,
      vec![DevcontainerConfig::new(
          EnvPath::new("/src/app/.devcontainer/../../../etc/devcontainer.json")?,
          None,
      )],
  )
  ```
  returns `Some(...)` in **both debug and release builds**, bypassing both `#[requires]` and `violation::report`. If any caller ever passes an uncanonicalized joined path, `DevcontainerProject::new`'s boundary check will fail to stop `devcontainer up --config ...` from referencing a file outside `root`. Likewise, `workspace_in_container` checks for `b".."` only in `below` (after `root`), not in `root` or `remote_folder`.

- **Recommended Fix:**
  - Add a pure helper `has_parent_component(path: &EnvPath) -> bool`:
    ```rust
    fn has_parent_component(path: &EnvPath) -> bool {
        path.as_bytes().split(|&b| b == b'/').any(|p| p == b"..")
    }
    ```
  - Require `!has_parent_component(&root) && !has_parent_component(&start) && configs.iter().all(|c| !has_parent_component(c.path()))` alongside `covers` in both the `#[requires]` contracts and the release-mode `violation::report` body checks of `DevcontainerProject::new` (and check `!has_parent_component(root) && !has_parent_component(remote_folder)` in `workspace_in_container`).
  - Add debug contract tests and a [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs) case using `/src/app/.devcontainer/../../../etc/devcontainer.json`.

---

### M-2: `strip_jsonc` accepts invalid leading/lone commas in `{,}` and `[,]`

- **Severity:** Medium (JSONC parser correctness)
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L102-L153) (`strip_jsonc`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L546-L557) (`trailing_commas_are_allowed`, `a_doubled_comma_is_still_an_error`)
- **Problem:**
  In `strip_jsonc`, `(b',', _) => comma = Some(i)` records **every** comma outside a string or comment regardless of whether a value preceded it, and `(b']' | b'}', _)` blanks `comma.take()` with a space:
  - `parse_config_name("{,}")` rewrites `"{,}"` to `"{ }"` and returns **`Ok(None)`** instead of `Err(DevcontainerParseError::Syntax { line: 1, column: 2 })`.
  - `parse_config_name(r#"{"name": "Rust", "features": [,]}"#)` rewrites `"[,]"` to `"[ ]"` and returns **`Ok(Some("Rust"))`** instead of `Err(DevcontainerParseError::Syntax { .. })`.

  Neither JSON nor JSONC (VS Code's `jsonc-parser` / Dev Containers CLI) permits a lone comma inside `{}` or `[]` without a preceding element or member. The existing `a_doubled_comma_is_still_an_error` test ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L552)) caught `[1,,]` only because blanking the *second* comma left the *first* comma still trailing.

- **Recommended Fix:**
  - Track `can_trail: bool` in `strip_jsonc`: initialize `false`; set `false` on `{`, `[`, `,`, `:`; set `true` after strings, `]`, `}`, and other non-whitespace value bytes; leave unchanged across whitespace and comments. Record `comma = Some(i)` only when `can_trail` is `true` (and always reset `can_trail = false` on `,`).
  - Add unit tests for `"{,}"`, `"{ /* c */ , }"`, and `r#"{"name": "Rust", "a": [,]}"#`.

---

### M-3: `NameVisitor` deserializes `"name"` into `serde_json::Value`, causing DOM allocation and asymmetric errors

- **Severity:** Medium (Untrusted-input memory amplification & error-handling consistency)
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L190-L199) (`json_error`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L216-L238) (`NameVisitor`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L631-L645) (`deep_nesting_never_overflows_the_stack`)
- **Problem:**
  Phase P2 runs `parse_config_name` automatically on untrusted `devcontainer.json` files (up to 1 MiB) **before** the project is trusted. Both [feature-devcontainer-detection_2026-12-26.md](file:///workspaces/guru/plans/feature-devcontainer-detection_2026-12-26.md) §5.3 and `NameVisitor`'s comment ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L216-L217)) state that non-string values are skipped without being stored.

  While keys other than `"name"` use `IgnoredAny`, `NameVisitor::visit_map` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L230-L231)) deserializes `"name"` into a full DOM:
  ```rust
  let value: serde_json::Value = map.next_value()?;
  name = value.as_str().map(str::to_owned);
  ```
  This introduces three defects when `"name"` is not a string:
  1. **>16× heap amplification on untrusted 1 MiB input:** A 1 MiB file containing `{"name": [0,0,0,...]}` (~524,000 numbers, or repeated `[{}]` objects) allocates >16 MiB of `Vec<serde_json::Value>` / `Map<String, Value>` nodes (repeated for each duplicate `"name"` key) solely to check `value.as_str()` (`None`) and immediately drop the tree.
  2. **Asymmetric `Syntax` errors on out-of-range JSON numbers:** Valid RFC 8259 JSON such as `{"name": [1e999]}` or `{"name": 1e999}` fails with `NumberOutOfRange` (which `serde_json::Error::classify()` reports as `Category::Syntax`), returning `Err(DevcontainerParseError::Syntax)` instead of `Ok(None)`, whereas `{"other": 1e999, "name": "Rust"}` returns `Ok(Some("Rust"))`.
  3. **Asymmetric recursion limit on nested non-string `"name"`:** `{"other": [[[...]]], "name": "x"}` succeeds at depth 100,000 via `IgnoredAny`'s iterative `ignore_value()`, whereas `{"name": [[[...]]]}` fails at `serde_json`'s recursion limit (128) with `Err(DevcontainerParseError::Syntax)` instead of `Ok(None)` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L631-L640)).

- **Recommended Fix:**
  - Replace `serde_json::Value` in `NameVisitor` with a small `NameValue(Option<String>)` `Deserialize` type whose `Visitor` keeps `Some(s)` in `visit_str` / `visit_string` and drains `visit_seq` / `visit_map` elements via `IgnoredAny` (returning `Ok(None)` with zero DOM allocation). Note that `serde_json`'s `deserialize_any` still parses a direct top-level number token like `{"name": 1e999}` via `parse_any_number`, so draining sequences and maps eliminates the >16 MiB DOM amplification, depth-2+ recursion errors, and `{"name": [1e999]}` failures; document the single-scalar `1e999` limit if kept.

---

### L-1: CR-only comments and line-1 BOM byte-column offset in `strip_jsonc`

- **Severity:** Low (Edge-case polish)
- **Locations:**
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L102-L126) (`strip_jsonc`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L170-L176) (`blank`)
  - [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L179-L186) (`position`)
- **Problem:**
  1. **CR-only (`\r`) `//` comments:** `blank()` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L171)) treats both `\n` and `\r` as line breaks, yet `strip_jsonc`'s `//` arm ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L121)) searches only for `b'\n'`. In a CR-only file (`"// header\r{\"name\": \"Rust\"}"`), the comment blanks the rest of the file through EOF and returns `Syntax` instead of stopping at `\r`.
  2. **Line-1 byte column after UTF-8 BOM:** Because `strip_jsonc` replaces the 3-byte UTF-8 BOM (`\xEF\xBB\xBF`) with three spaces, errors on **line 1** of a BOM-prefixed file (for example `"\u{FEFF}{/*"` → `UnclosedComment { line: 1, column: 5 }`) include those 3 bytes in `column`. This matches [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L26-L27) (*"columns count bytes, as `serde_json` does"*), and is worth pinning down with a unit test.

- **Recommended Fix:**
  - Terminate `//` comments at `b == b'\n' || b == b'\r'`, and add unit tests for CR-only `//` comments and BOM-prefixed error positions.

---

## 4. Positive Highlights & Areas Verified Without Issues

1. **Pure core layering & zero new dependencies ([layering.rs](file:///workspaces/guru/tests/layering.rs)):** `core::devcontainer` performs no filesystem, process, environment, or async I/O and adds zero crates to `Cargo.toml` (`D8`).
2. **UTF-8 & token-separation safety in `strip_jsonc` ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L102-L176)):**
   - Blanking comments in place with spaces (keeping line breaks) prevents adjacent tokens from coalescing (`1/*x*/2` stays two numbers → `Syntax` error) and preserves multi-line `serde_json` line/column offsets.
   - `/*/` cannot self-close because the search begins at `out.get(i + 2..)`, and nested `/* a /* b */ c */` fails as required by JSONC.
   - `string_end` handles a trailing `\` at EOF safely (`bytes.get(i)` returns `None`, delegating the unterminated string error to `serde_json`) and never splits multi-byte UTF-8 sequences because all delimiters are ASCII (`< 0x80`).
3. **Grapheme-cluster boundary safety ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L206-L212)):** Uses `unicode_segmentation::UnicodeSegmentation::grapheme_indices(true)` with an explicit `is_char_boundary` check, keeping combining characters (`e\u{301}`) and ZWJ emoji intact while preserving control characters raw so the UI layer's `make_visible` displays them visibly.
4. **Trailing token rejection ([devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L90)):** `deserializer.end()` rejects trailing non-whitespace tokens after the top-level object (`{"name": "x"} y`).
5. **Release-mode contracts & binary check (`D34`, [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs#L255-L310)):** Every `#[requires]` contract has a matching release-mode `core::violation::report` guard returning `None`, and the compiled release binary contains no `contracts` assertion strings.
6. **Error hierarchy & rustdoc compliance ([AGENTS.md](file:///workspaces/guru/AGENTS.md) §6.1, §6.4, §14):** `DevcontainerParseError` derives `Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error`, is wired into `guru::Error::Devcontainer` (`tests/error_types.rs`), and every public item carries clear `///` rustdoc with runnable `?`-based doctests.

---

## 5. Prioritized Remediation Checklist

1. **Fix `cut_name` blankness check order and `fuzz_devcontainer_json` input length (`H-1`):** Check `name.trim().is_empty()` after truncating (or trim before truncating) in [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L203-L214), raise `text_of` max length in [fuzz.rs](file:///workspaces/guru/tests/fuzz.rs#L463) from `60` to `160`, and add a 60-leading-space unit test.
2. **Reject `..` components at the `DevcontainerProject::new` boundary (`M-1`):** Add `has_parent_component` checks to `#[requires]` and release-mode guards in [devcontainer.rs](file:///workspaces/guru/src/core/devcontainer.rs#L332-L370) (and to `root`/`remote_folder` in `workspace_in_container`), plus debug and [release_contracts.rs](file:///workspaces/guru/tests/release_contracts.rs) traversal tests.
3. **Fix lone commas and remove `serde_json::Value` DOM allocation (`M-2`, `M-3`):** Track `can_trail` in `strip_jsonc` to reject `{,}` and `[,]`, and replace `serde_json::Value` in `NameVisitor` with a zero-DOM `NameValue` visitor that drains sequences/maps via `IgnoredAny`.
4. **Polish CR-only `//` comment handling and BOM column test (`L-1`):** Terminate `//` comments at `b'\n' | b'\r'` and add regression tests for CR-only comments and BOM-prefixed error positions.
