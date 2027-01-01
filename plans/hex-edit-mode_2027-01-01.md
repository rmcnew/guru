# guru: Hex Editing Mode Plan

| | |
|---|---|
| **Status** | Draft, revised after the plan review: waiting for the maintainer's decisions ([§11](#11-decisions)) and approval of the public items ([§5.9](#59-public-items)) |
| **Date** | 2027-01-01 |
| **Feature** | A hex editing mode that shows and edits a file's bytes, with a feature set comparable to bvi's and tools from other hex editors |
| **Builds on** | Design §1.4, §5.6, and D33 of the [initial design](../designs/completed/initial_design_2026-12-13.md); [AGENTS.md §2.3](../AGENTS.md#23-new-features-beyond-vim) |
| **Related documents** | [AGENTS.md](../AGENTS.md), [rust-instructions.md](../rust-instructions.md), [security review](../designs/completed/security_review_2026-12-25.md), the bvi(1) and bmore(1) manual pages of bvi 1.5.0 (as FreeBSD packages them), xxd(1) |

This plan adds the hex editing mode that design D33 left for a 1.x release. It describes what the
user sees, how the work divides between the editor core, the renderer, and a background worker,
the new types, options, and messages, the security rules, and the tests. It then splits the work
into phases that can each be reviewed as one pull request. Planning found problems in what exists
today that hex mode would make common, among them undo files and recovery data that do not record
how a file was decoded ([§3.2](#32-problems-found-while-planning)). Phase P1 fixes them before any
hex code is written. A review of the plan ([Plan Review](#plan-review-2027-01-01)) found gaps,
which this revision closes; [Responses to the Review](#responses-to-the-review) says where the plan
now answers each finding.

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

[Appendix A. bvi and guru](#appendix-a-bvi-and-guru)

[Plan Review (2027-01-01)](#plan-review-2027-01-01), and the
[Responses to the Review](#responses-to-the-review)

---

## 1. Summary

Hex mode shows a buffer as rows of bytes in the layout of `xxd`: an address, the bytes in
hexadecimal, and the same bytes as text.

```
00000000: 7f 45 4c 46 02 01 01 00 00 00 00 00 00 00 00 00  .ELF............
00000010: 03 00 3e 00 01 00 00 00 60 61 00 00 00 00 00 00  ..>.....`a......
00000020: 40 00 00 00 00 00 00 00 e8 2f 05 00 00 00 00 00  @......../......
```

Hex mode is a way a window shows its buffer, not a kind of buffer. `:Hex` turns it on and off,
and the buffer keeps its one text, its undo tree, and its file, so a text window and a hex window
can show the same buffer side by side. The keys follow Vim's grammar with a byte in place of a
character and a row in place of a line: `h` and `l` move by bytes and `j` and `k` by rows, `r`
replaces a byte (two hex digits in the hex pane, a character in the text pane), `R` overwrites,
`x` deletes, `y` and `p` yank and put bytes, `/` searches, `u` undoes, and `.` repeats. `<Tab>`
moves the cursor between the hex pane and the text pane.

From bvi, hex mode takes byte addresses, hex and text search, marks, overwriting by default with
inserting and deleting behind an option ('hexshift', bvi's `memmove`), the bit operations (`and`,
`or`, `xor`, `not`, `neg`, shifts, and rotations), writing a range of bytes to a file, and the ex
forms of insert, append, and change. From other hex editors it takes a data inspector, colors by
byte class, changed bytes marked until the next write, `<C-a>` and `<C-x>` on bytes and words,
grouped and little-endian display, yanking bytes as hex, a C array, escapes, base64, or xxd text,
checksums, a list of strings, filling, finding and replacing bytes, and a byte diff in diff mode.

The bytes are kept as a Latin-1 buffer, one character per byte, which a binary read already
makes, so hex mode needs no new storage. It works for files on this machine, on SSH hosts, and in
containers, because it reads and writes through the file service. The core lays out the rows,
parses patterns and numbers, and makes every edit an ordinary transaction; the renderer draws the
rows it is given; scans and edits of more than 16 MiB run in a background worker.

After the decisions (P0), the work is eight phases: representation safety (P1), the view and
navigation (P2), editing (P3), search (P4), ex commands and background work (P5), the inspector,
checksums, strings, and changed bytes (P6), hex diff (P7), and finishing (P8).

---

## 2. Requirements

### 2.1 From the request

| # | Requirement |
|---|---|
| R1 | A feature set comparable to bvi 1.5.0's: its screen, movement, hex and text search, marks, overwriting and (behind an option) inserting and deleting, yank and put, undo, the bit operations, writing ranges of bytes, the ex forms of input, and its options, where they fit guru. [Appendix A](#appendix-a-bvi-and-guru) maps each bvi command to guru's |
| R2 | Features of other hex editors: a data inspector (HxD, ImHex), colors by byte class (hexyl), changed bytes marked (HxD), increment and decrement, grouped and little-endian display (xxd), yanking and putting in other formats (xxd, C arrays, base64), checksums (HxD), a list of strings (strings(1)), filling, finding and replacing bytes, and a byte diff (vbindiff, dhex) |

### 2.2 From AGENTS.md and the design

| # | Requirement | Source |
|---|---|---|
| R3 | Exact bytes: a file opened in hex mode and written without changes is byte-identical, each edit changes exactly the bytes it names, and every change can be undone, redone, and repeated | NFR-6; AGENTS §6.1 |
| R4 | The core stays pure: layout, patterns, numbers, operations, formats, and checksums are core code without I/O, and the renderer only draws | AGENTS §8.2, §8.4 |
| R5 | The UI never blocks: work that can take more than a few frames runs in the background, can be cancelled, and never applies to a text that has changed since it started | AGENTS §9 |
| R6 | Text search keeps the Perl subset, and hex patterns compile to Perl patterns that pass the same validation | AGENTS §10.1 |
| R7 | Contracts at module boundaries; `Result` for everything typed, read, or pasted | AGENTS §7 |
| R8 | A fuzz target for each new parser of outside input | AGENTS §13 |
| R9 | Vim's behavior does not change outside hex windows; in hex windows the keys keep Vim's grammar, and each difference is documented | AGENTS §10 |
| R10 | The screen never shows a file's bytes raw | AGENTS §8.4, §11 |
| R11 | Undo files, recovery data, and reloads never apply history or text to a buffer decoded differently | AGENTS §6.1; design §5.6 |
| R12 | Works in every environment: this machine, SSH hosts, and containers | AGENTS §2.3 |
| R13 | Keystroke to frame within NFR-1 (16 ms at p99) in a file at the size limit, and opening as fast as `-b` opens today (NFR-3) | Design NFR-1, NFR-3 |
| R14 | The help, the README, and AGENTS.md describe the feature as built | AGENTS §14, §18 |

### 2.3 Not in scope

- Reading part of a file (bvi's `-s`, `-e`, and `-n`), and files larger than
  `[files] max_file_size_mib` ([Q1](#12-open-questions-and-later-work)).
- Devices and other special files: guru reads only regular files.
- Structure templates, disassembly, and entropy views (ImHex, 010 Editor).
- A diff that aligns inserted and deleted bytes ([Q4](#12-open-questions-and-later-work)); P7
  compares bytes at equal offsets.
- A pager like bmore.
- Vim's `go` and `:goto` in text windows ([Q7](#12-open-questions-and-later-work)).
- Appending bytes to a file (`>>`), which waits for guru's `:w >>`
  ([Q14](#12-open-questions-and-later-work)).
- Folding, other than the rows that hex diff collapses.

---

## 3. What Exists Today

### 3.1 Pieces the feature uses

| Piece | Where | What the feature uses |
|---|---|---|
| Binary reading | `files/decode.rs`; `Editor::file_loaded` in `core/editor/mod.rs` | A binary read decodes Latin-1, one character per byte, detects no line ending or BOM, and records a final line break in 'endofline' instead of the text. A NUL in the first 8 KiB sets 'binary'; `-b`, `++bin`, and `++nobin` choose it |
| Writing | `save_format` and `write_buffer` in `core/editor/files.rs`; the file service | A binary buffer is written in its encoding, with a final line break only when 'endofline' is set, through a temporary file and a rename, in every environment. `:{range}w {file}` writes part of a buffer to another file and leaves the buffer's modified state and undo file alone |
| The text | `core/text/` (`Text`, `ByteIdx`, `Edit`, `Transaction`) | In a Latin-1 buffer a byte's file offset is its character's index; `Text::char_to_byte` and `Text::byte_to_char` convert in O(log n) |
| Undo and its files, the recovery journal | `core/undo.rs`, `core/editor/undofile.rs`, `core/editor/recovery.rs`, `persist/` | Hex edits are ordinary transactions, so undo, redo, the journal, and undo files need no hex code (after P1) |
| Registers | `core/registers.rs`; 'clipboard' in `core/editor/mod.rs` | Bytes are Latin-1 characters in a charwise register. The system clipboard holds text, so hex windows give it only ASCII (D13) |
| Search | `core/search/` (`validate`, `Pattern`, `SearchTexts`) | Hex patterns compile to validated Perl patterns and run over the cached contiguous copy of the text |
| Command-line history | `HistoryKind` in `core/editor/cmdhistory.rs` | A kind for hex patterns |
| Options | The `options!` table and its `Rule`s in `core/options/mod.rs` | The new options are rows of the table, and `[editor]` sets their global values through the same checks as `:set` |
| Keymaps | `core/keymap/`; `lsp_keymaps` in `core/editor/mappings.rs` | A hex keymap layer consulted in hex windows after the user's mappings, as the LSP layer is in buffers with a server |
| Named actions | `NamedAction` in `core/keymap/mapping.rs` | `hex.toggle` and `hex.pane` |
| Ex commands and ranges | `core/ex/commands.rs`; `AddressContext` and `RangeItem::Visual` in `core/ex/range.rs`; `SUBCOMMANDS` in `core/editor/cmdcomplete.rs` | `:Hex`, its subcommands and their completion, and an address context whose lines are rows |
| Window state | `Window` in `core/layout/window.rs` | A field for hex mode's state, as `diff_saved` holds diff mode's |
| The cursor's rule | `Editor::cursor_is_valid` in `core/editor/mod.rs`, which `handle`, `open`, and `run_startup_commands` ensure | It keeps a Normal-mode cursor off line breaks; hex windows get a rule of their own ([§5.4](#54-offsets-rows-and-the-cursor)) |
| Positions through changes | `ChangeSet::map_position` in `core/text/change.rs`; `map_other_windows` in `core/editor/windows.rs` | Other windows' cursors and top lines, marks, and the jump and change lists follow each change; hex edits add overwrites ([§5.5](#55-keys-and-edits)) |
| Scrolling | `core/editor/view.rs` | Scrolling by rows |
| Drawing and the status line | `draw_window` in `ui/render.rs`; `StatusComponent` in `core/presentation.rs` | A hex path in `draw_window`; the Position component shows the address and the byte |
| The mouse | `MouseTarget::Text` in `core/editor/mouse.rs` | A click on a byte in either pane |
| Themes | `Group` and `DEFAULT_LINKS` in `core/theme/mod.rs`; `runtime/themes/`; `runtime/themes/vim/generate.vim` | New groups with default links |
| Diff mode | `core/diff/`, `app/diff.rs` | Hex diff (P7) |
| Background work | `app/syntax.rs`, `app/diff.rs`; the jobs of `:grep` and `:make` in `core/editor/jobs.rs` and `core/editor/global.rs` | The pattern for the hex worker, and the way commands and typed keys wait for a job (`waiting_job`, `commands_hold_input`) and CTRL-C stops it (`interrupt_commands`) |
| Reading into a buffer | `ex_read` in `core/editor/filecmd.rs` | `:Hex read` reads a file's bytes through a reader buffer with binary read options, as `:r` reads a file |
| Character information | `ga`, `g8`, and `<C-g>` in `core/editor/normal.rs`; `is_unprintable`, `visible_form`, and `visible_width` in `core/text/display.rs` | Extended in hex windows, which show a character only in a form that is safe for the terminal |
| Command-line arguments | `Args` in `app/args.rs`; `EditorConfig` in `core/editor/mod.rs` | `--hex` |
| BLAKE3 | The `blake3` crate, already used for recovery checksums and SSH | The text hash of undo files, and the `blake3` checksum |

### 3.2 Problems found while planning

1. **The final line break is not in the text.** A binary read removes a final 0x0A and sets
   'endofline' instead, so the text lacks the file's last byte. A hex window must show that byte
   and let it be changed or deleted. [§5.3](#53-the-final-line-break) moves it into the text.
2. **'binary' does not mean one character per byte.** `:set binary` changes 'textwidth',
   'wrapmargin', and 'expandtab', but not the text or its encoding, so a buffer read as UTF-8 can
   be 'binary' and hold characters above U+00FF. Hex mode works only on byte buffers, which are
   'binary' and Latin-1, and `:Hex` reads a file again as bytes when its buffer is not one
   ([§5.2](#52-byte-buffers)).
3. **Undo files do not record the text their history belongs to.** An undo file is checked
   against the file's hash and by applying each of its changes. But the same file read with
   `-b`, with `++enc=latin1`, or as UTF-8 gives different texts with the same file hash, and
   history recorded for one reading can apply to another wherever its offsets happen to fit;
   undo then makes text that never existed. Where two readings give the same text, as for a file
   of ASCII text, a history made in one can still hold text that the other writes as other bytes
   (`é`), or cannot write (`€` in Latin-1). `:Hex` makes switching readings common. P1 records
   the reading and a hash of the text.
4. **Recovery data does not record the buffer's form.** A recovery snapshot's header
   (`SnapshotHeader`) records the file and a checksum, but not the encoding, 'binary',
   'fileformat', 'endofline', or the BOM. Recovery reads the file as any read would and replaces
   its text with the recovered text, so a buffer edited after `-b`, `++enc`, or
   `:set fileencoding` comes back in another form, and writing it gives bytes other than the ones
   the lost session would have written. Recovery data is looked for only after the file has been
   read (`find_recovery`), so data made for another reading needs the file read again. P1
   records the form, reads the file again when the reading differs, and restores the form.
5. **xxd is not installed in CI.** Ubuntu's Vim package only recommends `xxd`, and both CI and
   the devcontainer's `Containerfile` install packages with `--no-install-recommends`. The
   layout's differential test needs it, so P2 names `xxd` in both.
6. **'fileformat' applies to binary buffers.** `save_format` takes the line ending from
   'fileformat' even when 'binary' is set, so `:set fileformat=dos` in a `-b` buffer writes CR LF
   for every LF. Vim writes a binary buffer as if 'fileformat' were `unix` (`:help 'binary'`). P1
   does the same (D24).
7. **Reading a file again in another form keeps the undo history.** `:e ++bin`, `:e ++nobin`, and
   `:e ++enc` read through the reload path, which records a reload of up to 10,000 lines as an
   undo step, as Vim's 'undoreload' does. Undoing it gives back text of the other reading, which
   the new form writes as other bytes. P1 keeps a history across a change of reading only when
   the text of every state of it is the same bytes in both readings (D23).
8. **Positions inside a replaced range move to its start.** `ChangeSet::map_position` moves a
   mark, another window's cursor, or a jump inside a replaced range to the range's start. That
   suits text, but hex edits mostly overwrite, and one `:%Hex xor ff` would move every mark of
   the file to its first byte. P1 adds overwrites, which keep such positions at their offsets
   ([§5.5](#55-keys-and-edits)).

---

## 4. User Experience

### 4.1 Entering and leaving hex mode

- `:Hex` (or `:Hex toggle`) turns hex mode on or off in the current window; `:Hex on` and
  `:Hex off` set it. The window option 'hex' shows the state, and `:set hex` and `:set nohex` do
  what `:Hex on` and `:Hex off` do, refusals included.
- `<Leader>x` is mapped by default to the named action `hex.toggle`.
- `guru --hex {file}…` reads the files as bytes (it implies `-b`) and shows them in hex mode.
  `guru -R --hex` views them read-only, and `guru -d --hex` compares them (P7).
- Hex mode needs a byte buffer ([§5.2](#52-byte-buffers)). In a window whose buffer is not one,
  `:Hex on`:
  - reads an unmodified file buffer again as bytes, as `:e ++bin` would. It keeps the buffer's
    undo history when the bytes give the same text and every text the history holds is ASCII, so
    that the text of each state of it is the same bytes in both readings (D23); otherwise the
    history starts anew, and the message says so;
  - refuses a modified buffer with `buffer is modified: write it, or use :Hex! to discard the
    changes`; `:Hex!` discards them and reads the file again;
  - makes an empty buffer without a file a byte buffer;
  - refuses any other buffer without a file, and buffers that are neither file nor scratch
    buffers (help, the file tree, lists, the agent pane).
- A file read for the first time into a hex window (`:e`, `:n`, the picker, the file tree) is
  read as bytes.
- While a hex window shows a buffer, the buffer keeps its form (D25): `:set nobinary` for it, and
  `:e` with `++nobin` or `++enc` in any of its windows, are refused with a message that names
  `:Hex off`. The other settings that decide how text becomes bytes cannot change a byte buffer's
  bytes: 'fileencoding' and 'fixendofline' do not apply while 'binary' is set, 'fileformat' does
  not either after P1 (D24), and setting 'endofline' moves a line break into the text
  ([§5.3](#53-the-final-line-break)). guru has no 'bomb': a read finds a BOM, and a binary read
  never does.
- `:Hex off` shows the buffer as text again, with the cursor moved off a line break as the
  Normal-mode rule of text windows requires. It stays a byte buffer, as after `-b`;
  `:e ++nobin` reads it as text again. Once its final line break has moved into its text,
  `:set nobinary` is refused in it, with a message that names `:e ++nobin`
  ([§5.3](#53-the-final-line-break)).
- Hex mode belongs to the window. A buffer remembers for the session whether it was last shown
  in hex mode, and a window that switches to it shows it that way again (D18). `:split` copies
  the window's hex mode with its other options.

### 4.2 The screen

A hex window shows rows in xxd's format (D11):

```
{address}: {groups}  {text}
```

- **Address:** the offset of the row's first byte plus 'hexoffset', in lowercase hex, at least
  8 digits, and more when the file's last address needs them.
- **Groups:** 'hexcolumns' bytes in groups of 'hexgroup' bytes, separated by a space. With
  'hexendian' set to `little`, each group shows its bytes in reverse, as `xxd -e` does, and a
  short last group is aligned right. 'hexupper' shows the bytes' digits in uppercase, as `xxd -u`
  does; the address stays lowercase, as in xxd.
- **Text:** two spaces after the groups (the last row is padded so that its text lines up), then
  one character per byte: printable ASCII as itself and, with 'hextext' set to `latin1`, also
  printable Latin-1 (0xA1 to 0xFF except 0xAD). Every other byte is `.`.

With the defaults a row holds 16 bytes and is 75 columns wide, as `xxd -g 1` prints it. A window
too narrow for 'hexcolumns' shows fewer bytes in each row: as many as fit, in multiples of
'hexgroup', and in multiples of 8 when 8 fit. 'hexcolumns' set to 0 fits as many as the width
allows, by the same rule. Rows after the end of the file show `~`, as lines after the end of a
buffer do, and an empty buffer shows one row holding only its address.

Colors:

- every byte by its class, in both panes: NUL, printable ASCII, ASCII white space, other control
  characters, and 0x80 to 0xFF each have a group ([§5.8](#58-drawing));
- the address;
- the cursor's byte in the other pane, so that the cursor shows in both;
- the Visual selection and search matches in both panes (Visual, Search, IncSearch);
- bytes that differ from the file at the same offset since it was last read or written (P6);
- characters that are not bytes (above U+00FF, typed in a text window of the buffer), which show
  as `??` in the hex pane and `?` in the text pane; the buffer cannot be written until they are
  removed, as today, and [§5.2](#52-byte-buffers) says what each command does with them.

The status line and messages:

- The Position component shows the cursor's address and byte (`00000018: 60`), then its place
  (`Top`, `Bot`, `All`, or a percentage). In Insert and Replace mode the mode message names the
  pane (`-- REPLACE hex --`).
- `<C-g>` shows the file's name and size and the cursor's offset:
  `"tool" [binary] 198432 bytes, offset 24 (0x18) --0%--`.
- `ga` shows the byte as it shows a character, with its binary value added:
  `<H>  72,  Hex 48,  Octal 110,  Binary 01001000`. On a character that is not a byte, it shows
  the character as text windows do and adds `not a byte`.
- `g8` decodes the UTF-8 sequence that starts at the cursor (`e2 82 ac: € U+20AC`), or says that
  it is not valid UTF-8, or that it reaches a character that is not a byte. It shows the
  character itself only when it is printable (`is_unprintable` is false for it) and at least one
  column wide, and otherwise only its code point (`e2 80 ae: U+202E`), so that neither a
  bidirectional control nor a combining mark, which has no width and would join the cell before
  it, reaches the terminal.

### 4.3 Options

| Option | Short | Type | Scope | Default | Meaning |
|---|---|---|---|---|---|
| 'hex' | — | Boolean | Window | off | The window shows its buffer in hex mode |
| 'hexcolumns' | 'hxc' | Number, 0 to 256 | Window | 16 | Bytes in a row; 0 fits as many as the window's width allows |
| 'hexgroup' | 'hxg' | Number: 1, 2, 4, or 8 | Window | 1 | Bytes in a group (xxd's `-g`) |
| 'hexendian' | 'hxe' | String: `big` or `little` | Window | `big` | The byte order of groups, of the inspector, and of `<C-a>` and `<C-x>` (`little` is xxd's `-e`) |
| 'hexupper' | 'hxu' | Boolean | Global | off | Uppercase hex digits for the bytes (xxd's `-u`) |
| 'hexoffset' | 'hxo' | Number, 0 to 2⁶³ − 1 | Buffer | 0 | Added to the addresses shown and read by `:Hex goto` (xxd's `-o`, bvi's `offset`) |
| 'hexshift' | 'hxs' | Boolean | Buffer | off | Edits may insert and delete bytes, moving the bytes after them (bvi's `memmove`) |
| 'hextext' | 'hxt' | String: `ascii` or `latin1` | Window | `ascii` | Which bytes the text pane shows as characters |
| 'hexwordlength' | 'hxw' | Number, 1 to 256 | Global | 4 | The shortest string for `w`, `b`, `e`, `iw`, and `:Hex strings` (bvi's `wordlength`) |
| 'hexinspector' | 'hxi' | Boolean | Window | off | Shows the inspector below the rows |

Existing options apply with rows in place of lines: 'scroll', 'scrolloff', 'whichwrap',
'wrapscan', 'hlsearch', 'incsearch', 'readonly', and 'modifiable'. 'ignorecase' and 'smartcase'
apply only to patterns typed in the text pane. The short names are a proposal (D22); none of them
is taken today. 'hexgroup' takes only the values listed, from `:set`, `:setlocal`, and `[editor]`
alike, because the option table gets a rule for a set of numbers (P2).

### 4.4 Moving

| Keys | In a hex window |
|---|---|
| `h`, `l`, `<Left>`, `<Right>`, `<BS>`, `<Space>` | One byte back or forward; whether they cross rows follows 'whichwrap', as it does for lines |
| `j`, `k`, `<Down>`, `<Up>`, `<C-n>`, `<C-p>`, `<C-j>` | One row down or up, in the same column |
| `+`, `-`, `<CR>` | One row down or up, to its first byte |
| `0`, `^`, `_`, `<Home>` | The row's first byte (`{count}_` goes down count−1 rows first) |
| `$`, `<End>` | The row's last byte (`{count}$` goes down count−1 rows first) |
| `{count}\|` | Byte `count` of the row |
| `gg`, `{count}G` | Row `count`, counted from 1 (without a count, `gg` goes to the first row and `G` to the last) |
| `{count}go` | Byte `count` of the file, counted from 1 as Vim's `go` counts (the first byte without a count), without 'hexoffset'; a count past the end goes to the last byte, as in Vim |
| `{count}%` | The row that holds the byte `count` percent into the file |
| `H`, `M`, `L` | The top, middle, or bottom row of the window |
| `<C-f>`, `<C-b>`, `<C-d>`, `<C-u>`, `<C-e>`, `<C-y>`, `<PageDown>`, `<PageUp>` | Scrolling by rows, as by lines |
| `zt`, `zz`, `zb`, `z<CR>`, `z.`, `z-` | The cursor's row at the top, middle, or bottom of the window |
| `w`, `b`, `e`, `ge` | The start or end of the next or previous string: a run of at least 'hexwordlength' printable ASCII bytes, as strings(1) finds them |
| `W`, `B`, `E`, `gE` | The same for strings that end at a NUL or a line break (C strings and lines of text), as bvi's `W` and `B` |
| `f`, `F`, `t`, `T`, `;`, `,` | A byte in the row: two hex digits in the hex pane (`f0a`), a character in the text pane |
| `m{a-zA-Z}` | Marks the byte |
| `'{mark}`, `` `{mark} `` | The marked byte's row (its first byte), or the marked byte, as `'` and `` ` `` go to a line or a character |
| `''`, ``` `` ```, `<C-o>`, `g;`, `g,` | The jump list and the change list |
| `<Tab>` | The same byte in the other pane (the named action `hex.pane`) |
| The mouse | A click puts the cursor on the byte in the pane clicked, a drag selects bytes, and the wheel scrolls rows |

Counts work as they do for characters and lines. In a terminal that cannot tell `<C-i>` from
`<Tab>`, `<C-i>` switches panes in hex windows too; where guru turns on the keyboard protocol,
`<C-i>` still goes forward in the jump list (D5).

`{count}go` and `:Hex goto` count differently, as Vim's `go` and xxd's addresses do: `go` counts
the file's bytes from 1 and ignores 'hexoffset', and `:Hex goto` takes an address as the window
shows it, counted from 0 with 'hexoffset' added ([§4.9](#49-numbers-addresses-and-byte-lists)).
With 'hexoffset' at 0, `25go` and `:Hex goto 0x18` go to the same byte. The help and the error
messages say which count they read.

### 4.5 Editing

With 'hexshift' off, which is the default (D4), no edit moves a byte to another offset: an edit
may replace bytes with as many others, add bytes after the end of the file, or remove bytes from
the end. A command that would do more is refused before it changes anything, with a message that
names the option: `inserting or deleting bytes moves the bytes after them: set 'hexshift'`. With
'hexshift' on, the keys below insert and delete anywhere.

| Keys | In a hex window |
|---|---|
| `r` | Replaces the byte: with the byte of the next two hex digits in the hex pane (`r0a`), with the next character's byte in the text pane. `{count}r` replaces count bytes, and Visual `r` fills the selection |
| `R` | Overwrites from the cursor until `<Esc>`: hex digits in the hex pane, a nibble at a time, and characters in the text pane. After the last byte it adds bytes. `<BS>` goes back and puts back what was there. The rules for digits are below (D26) |
| `i`, `a` | Inserts before or after the cursor's byte: hex digits in the hex pane, characters in the text pane. With 'hexshift' off, only at the end of the file: `a` on the last byte, or `i` in an empty buffer |
| `I`, `A` | Inserts at the start of the row, or after its end ([Q11](#12-open-questions-and-later-work)). With 'hexshift' off, only `A` on the last row |
| `x`, `<Del>`, `X` | Deletes count bytes at or before the cursor. With 'hexshift' off, only at the end of the file |
| `d{motion}`, `dd`, `D` | Deletes the bytes a motion covers, count rows, or the rest of the row, by the same rule |
| `c{motion}`, `cc`, `C`, `s`, `S` | Deletes, then inserts, by the same rule |
| `y{motion}`, `yy`, `Y` | Yanks bytes, or count rows of bytes, into a register, always charwise (D13) |
| `p`, `P`, `gp`, `gP` | With 'hexshift' on, inserts the register's bytes after or before the cursor's byte. With it off, overwrites from the byte after the cursor (`p`) or from the cursor (`P`), adding bytes past the end. `gp` and `gP` leave the cursor after the bytes |
| `~`, `g~`, `gu`, `gU`, `g?` | Changes the case of ASCII letters (`g?`: rot13) and leaves every other byte alone, so no length changes |
| `<C-a>`, `<C-x>` | Adds or subtracts count to the group the cursor is in, as the window shows it: the 'hexgroup' bytes from the cursor's offset rounded down to a multiple of 'hexgroup', read in 'hexendian' order, wrapping around. A short last group is a number of its own width (D27) |
| `.` | Repeats the last change at the cursor |
| `u`, `<C-r>`, `g-`, `g+`, `:undo`, `:earlier`, `:later` | The undo tree, as in text windows. Each command, and each Insert or Replace session, is one step |

**Visual mode.** `v` selects the bytes from one to another across rows, `V` selects whole rows,
and `<C-v>` selects the same columns in each row.

- With `v` and `V`: `d`, `x`, `c`, and `s` (by the 'hexshift' rule), `y`, `r`, `~`, `u`, `U`,
  `g?`, `<C-a>` and `<C-x>` (on each group in the selection; the selected bytes of a group that
  the selection covers only in part are a number of their own width, as Vim's Visual `<C-a>`
  reads only the selected text), `p` (replaces the selection with the register's bytes; a
  register of another length moves bytes, so it needs 'hexshift'), and `:`, whose range `'<,'>`
  is then the bytes selected.
- With `<C-v>`: `y` (the block's bytes, one row after another), `r`, the case operators, `<C-a>`
  and `<C-x>` (on each row's part of the block, by the rule of `v`), and `:` with the commands
  that [§4.8](#48-ex-commands) lists for blocks (D28). Keys that would delete or insert are
  refused.

**Text objects.** `iw` is the string under the cursor and `aw` the string with the NUL bytes
after it; `iW` and `aW` do the same for strings that end at a NUL or a line break. Other text
objects are refused.

**Registers and the clipboard** (D13). A register holds bytes as Latin-1 characters, so bytes
yanked in one hex window are put unchanged in another. `p` in a hex window refuses a register that
holds characters above U+00FF, such as text yanked from a UTF-8 buffer, and names `:Hex put utf8`,
which puts the text's UTF-8 bytes. The system clipboard holds text, which other programs read as
UTF-8 and some cut at a NUL, so a hex window gives it only ASCII:

- 'clipboard' does not apply in hex windows: a yank, delete, or put without a register name uses
  the unnamed register whatever `unnamed` and `unnamedplus` say, so that `y` and `p` carry bytes
  exactly. A text window's `p` with 'clipboard' set still reads the clipboard; `"0p` puts the
  last hex yank there.
- A yank or delete into `+` or `*` is refused, and changes nothing, unless its bytes are printable
  ASCII, tabs, and line breaks. The message names `:Hex yank {format} +`, which puts the bytes on
  the clipboard as hex, base64, a C array, escapes, xxd rows, or UTF-8 text
  ([§4.10](#410-formats)).
- A put from `+` or `*` takes text that is all ASCII as its bytes, and refuses other text with a
  message that names `:Hex put utf8 +` (the text's UTF-8 bytes) and `:Hex put raw +` (its
  characters as Latin-1 bytes).

**Insert and Replace mode.** In the hex pane only hex digits are typed, and a digit is the unit
of typing (D26):

- In Replace mode a digit replaces one nibble and keeps the other: typing `a` over `45` gives `a5`,
  and `7` then gives `a7` and moves to the next byte. After the last byte, a digit adds a byte
  whose low nibble is 0 until its second digit is typed.
- In Insert mode the first digit of a pair inserts a byte whose low nibble is 0, and the second
  sets it.
- `<BS>` takes back the last digit typed. In Replace mode it puts back the nibble that was there,
  and it removes a byte that Replace mode added when it takes back that byte's first digit. In
  Insert mode it sets the low nibble back to 0, or removes the byte when it takes back its first
  digit. Before the first digit typed, `<BS>` works as in text windows: in Replace mode it moves
  back a byte, and in Insert mode it deletes the byte before the cursor as 'backspace' allows, by
  the 'hexshift' rule.
- `<Esc>` keeps a byte as it shows: after one digit, with the new high nibble and, in Replace
  mode, the old low nibble. As in Vim, the cursor ends on the last byte typed.
- Anything else that moves the cursor (the arrow keys, the mouse, a command after `<C-o>`, a
  change made in another window) puts it on the first digit of a byte.

In the text pane each character is typed as its byte: a character above U+00FF is refused, and
`<C-v>` types a byte by its code, as it types a character in Vim (`<C-v>x0a`, `<C-v>255`). `<BS>`,
`<Del>`, the arrow keys, `<C-o>`, `<C-r>{register}` (the register's bytes, by the rule of `p`), and
`<Esc>` work in both panes. `<CR>` and the keys that work on words, lines, indents, or completion
(`<C-w>`, `<C-u>`, `<C-t>`, `<C-d>`, `<C-n>`, `<C-p>`) are refused.

### 4.6 Keys refused in hex windows

Keys that work on lines, on words of text, or on program structure are refused with
`{key} is not available in hex windows`: `J`, `gJ`, `>`, `<`, `=`, `gq`, `gw`, `!`, `&`, `g&`,
`o`, `O`, `U` in Normal mode, `K`, `gd`, `gD`, `gf`, `(`, `)`, `{`, `}`, `[[`, `]]`, `[]`, `][`,
`%` without a count, the fold commands, and the keys of language servers, Git hunks, and
diagnostics. In hex diff, `]c`, `[c`, `do`, and `dp` work ([§4.12](#412-diff)).

### 4.7 Searching

`/` and `?` read a hex pattern in the hex pane and a Perl pattern in the text pane (D6). A Perl
pattern runs over the bytes as Latin-1 characters, so `\x{00}` is a NUL, `[\x{80}-\x{ff}]` a high
byte, and `.` any byte but 0x0A; 'ignorecase' and 'smartcase' apply to it.

Hex patterns (D7):

| Syntax | Matches |
|---|---|
| `de ad be ef`, `deadbeef` | Those bytes; spaces are optional, but each byte needs both of its digits |
| `??` | Any byte |
| `d?`, `?f` | A byte with that high or low nibble |
| `"GIF8"` | The bytes of the text, one per character; characters above U+00FF are refused, and `\"` and `\\` stand for `"` and `\` |
| `{n}`, `{n,m}` after a byte or a wildcard | That many of it: `00{16}` is sixteen NULs, and `00{0,4}` up to four. `m` (or `n` alone) is from 1 to 65,535, and `n` is at most `m` |

- A hex pattern matches bytes exactly, whatever 'ignorecase' says.
- A hex pattern matches at least one byte: an empty pattern, empty quoted text (`""`), and a
  pattern whose every item may repeat zero times are refused. A pattern has at most 65,536
  items, and its compiled form must fit the regex engine's size limit (D7,
  [§5.6](#56-search)).
- Search offsets work with bytes for characters and rows for lines: `/ff d8/e` puts the cursor
  on the match's last byte, `/ff d8/s+2` two bytes after its start, and `/ff d8/+1` on the next
  row.
- `n` and `N` repeat the search in either pane, and 'wrapscan' applies. Matches may span rows.
- `*` and `#` search for the group under the cursor in the hex pane, and for the string under the
  cursor in the text pane.
- `gn` and `gN` select the next or previous match.
- 'hlsearch' and 'incsearch' show matches in both panes.
- Hex patterns have a history of their own, which `/` in the hex pane recalls.
- `:Hex find {pattern}` searches for a hex pattern from either pane, `:Hex grep {pattern}` lists
  the matches in the location list (at most 100,000, [§5.7](#57-background-jobs)), and
  `:Hex replace` replaces matches ([§4.8](#48-ex-commands)).

### 4.8 Ex commands

In a hex window an ex range counts rows, as it counts lines in a text window: `:.,+3` is the
cursor's row and the next three (D8). A Visual range (`:'<,'>` right after Visual mode) is the
bytes selected; after `<C-v>` it is the block's part of each row, which only some commands take
(below). Without a range, a command works on what the last column says. The subcommands other
than `toggle`, `on`, and `off` work only in hex windows, and other windows refuse them.

| Command | Does | Without a range |
|---|---|---|
| `:Hex`, `:Hex toggle`, `:Hex on`, `:Hex off` | [§4.1](#41-entering-and-leaving-hex-mode); `:Hex!` discards a modified buffer's changes before reading it again | — |
| `:Hex pane [hex\|text]` | Moves the cursor to that pane, or to the other one | — |
| `:Hex goto {address}` | Goes to a byte by its address as shown, 'hexoffset' included ([§4.9](#49-numbers-addresses-and-byte-lists)) | — |
| `:[range]Hex find {pattern}` | Searches forward for a hex pattern | Whole buffer |
| `:[range]Hex grep {pattern}` | Lists the matches, which do not overlap, in the location list, at most 100,000 | Whole buffer |
| `:[range]Hex replace/{pattern}/{bytes}/` | Replaces every match with the bytes, with any delimiter, as `:s` takes | Whole buffer |
| `:[range]Hex and {bytes}`, `or {bytes}`, `xor {bytes}` | Combines each byte with the byte list, repeated across the range: `:Hex xor de ad be ef` applies a four-byte key | Row |
| `:[range]Hex not`, `neg` | Inverts each byte's bits, or negates it (two's complement) | Row |
| `:[range]Hex shl [n]`, `shr [n]`, `rol [n]`, `ror [n]` | Shifts or rotates each byte by n bits (1 without n) | Row |
| `:[range]Hex fill {bytes}` | Overwrites the range with the byte list, repeated | Row |
| `:[range]Hex set {bytes}` | Overwrites from the range's first byte, adding bytes past the end | Cursor |
| `:[range]Hex insert {bytes}`, `append {bytes}` | Inserts before the range's first byte, or after its last | Cursor |
| `:[range]Hex change {bytes}` | Replaces the range with the bytes | Cursor |
| `:[range]Hex write {file}` | Writes the range's bytes, exactly, to a file; `:Hex! write` replaces a file that exists. Appending (`>>`) waits for `:w >>` (D30) | Whole buffer |
| `:[range]Hex read {file}` | Inserts a file's bytes after the range's last byte; `:Hex! read` overwrites from the byte after it instead | Cursor |
| `:[range]Hex yank [{format}] [{register}]` | Yanks the bytes in a format ([§4.10](#410-formats)) | Row |
| `:Hex put [{format}] [{register}]` | Reads a register's text in a format and puts the bytes as `p` does | — |
| `:[range]Hex checksum [{algorithm}] [{register}]` | Shows a checksum ([§4.11](#411-checksums-strings-and-the-inspector)), and stores it in the register if one is named | Whole buffer |
| `:[range]Hex strings [{length}]` | Lists the strings of at least `length` bytes ('hexwordlength' without one) in the location list, at most 100,000 | Whole buffer |
| `:Hex inspect` | Shows or hides the inspector ('hexinspector') | — |

- Each command is one undo step. As in Vim, `.` does not repeat ex commands, and `@:` does.
- The 'hexshift' rule applies: `insert`, `append`, `read` without `!`, and `change` and
  `replace` that change the length need it, unless they only add or remove bytes at the end.
- With a `<C-v>` block (D28), `and`, `or`, `xor`, `not`, `neg`, `shl`, `shr`, `rol`, `ror`, and
  `fill` work on each row's part of the block on its own, a byte list starting again in each row,
  so that a key meets each row's fields at the same place; `yank`, `checksum`, and `write` take
  the block's bytes one row after another, as `y` does. The other subcommands, and every other ex
  command, refuse a block.
- `:w` and the other writing commands work as in text windows, and `:{range}w {file}` in a hex
  window writes the range's bytes without a line break after them, as `:Hex write` does. Like
  `:{range}w {file}` in a text window, it leaves the buffer's modified state, its saved text, and
  its undo file alone, and writing part of a buffer to its own file needs `!` (E140). `:%s` works
  on the bytes as Latin-1 text, and refuses a substitution that changes the length when
  'hexshift' is off.
- Other ex commands that take lines (`:d`, `:y`, `:m`, `:t`, `:j`, `:>`, `:<`, `:normal` with a
  range, `:g`, `:v`, `:s` with a range other than `%`, `:sort`, `:r`, and filters) are refused in
  hex windows with a message that names the `:Hex` command to use, where there is one. In a text
  window, `:g` and `:v` refuse to run `:Hex` in any form, since it works on bytes or changes how
  the window shows its buffer, so `:g` never runs one.
- A command that runs in the hex worker ([§5.7](#57-background-jobs)) is waited for by the
  macro, mapping, `:normal`, `:ldo`, or line of commands that ran it, as `:grep` is, and an edit
  holds typed keys until it is done (D29).

### 4.9 Numbers, addresses, and byte lists

- **Numbers** (D19), in shift counts, string lengths, and addresses: decimal (`4096`), hex
  (`0x1000`), octal (`0o10000`), or binary (`0b1_0000_0000_0000`), with `_` allowed between
  digits, and the suffixes `k` (1,024) and `m` (1,048,576): `4k`, `0x10k`. Leading zeros do not
  make a number octal, as they do in bvi. A number above 2⁶⁴ − 1, with or without its suffix, is
  an error.
- **Addresses** (`:Hex goto`): a number is an address as shown, 'hexoffset' included, so the
  first byte's address is 'hexoffset'; `+n` and `-n` count from the cursor, and `$` is the last
  byte. An address outside the file, one below 'hexoffset' included, is an error that names the
  file's first and last addresses. The arithmetic is checked and never wraps. `{count}go` counts
  from 1 instead and ignores 'hexoffset' ([§4.4](#44-moving)).
- **Byte lists** (`and`, `or`, `xor`, `fill`, `set`, `insert`, `append`, `change`, and
  `replace`'s bytes): hex pairs and quoted text, as in a hex pattern without wildcards or
  repetition: `00`, `de ad be ef`, `"key"`, `"MZ" 90 00`.

### 4.10 Formats

`:Hex yank {format}` writes bytes as text, and `:Hex put {format}` reads that text back, allowing
white space and line breaks between bytes. `y` yanks in the `raw` format.

| Format | The bytes `48 69 0a` as text |
|---|---|
| `raw` | The bytes as Latin-1 characters, as `y` yanks them |
| `hex` | `48690a` |
| `spaced` | `48 69 0a` |
| `c` | `0x48, 0x69, 0x0a`, with 'hexcolumns' bytes on a line (valid in C, C++, Rust, and Go array literals) |
| `escaped` | `\x48\x69\x0a` |
| `base64` | `SGkK` |
| `xxd` | The rows as the window shows them, which `xxd -r` reads back |
| `utf8` | Yanking: the bytes decoded as UTF-8 (`Hi` and a line break), refused at the first byte that is not valid UTF-8. Putting: the text's UTF-8 bytes |

Every format but `raw` refuses a range that holds a character that is not a byte; `raw` copies it,
as `y` does. `:Hex yank {format} +` (or `*`) puts the text on the system clipboard; with `raw`, it
does so only when the bytes are printable ASCII, tabs, and line breaks (D13).

### 4.11 Checksums, strings, and the inspector

- **Checksums** (`:Hex checksum`): `crc32` (the default; the CRC-32 of zlib and PNG), `adler32`,
  `sum8`, `sum16`, and `sum32` (the sum of the bytes modulo 2⁸, 2¹⁶, or 2³²), `xor8`, and
  `blake3`. The result names the algorithm and the range: on the nine bytes `123456789`,
  `:'<,'>Hex checksum` shows `crc32 of 9 bytes at 0x10: cbf43926`. The SHA family needs a new
  dependency ([Q13](#12-open-questions-and-later-work)). A range that holds a character that is
  not a byte is refused.
- **Strings** (`:Hex strings`): runs of printable ASCII bytes and tabs, at least the given length
  long, as `strings -a` finds them, go into the location list with their addresses
  (`00000130: GCC: (GNU) 14.2.0`). `:lopen` lists them, and choosing one goes to its first byte.
  The list holds at most 100,000 strings, and the command says so when it stops there; an entry
  shows at most the first 200 bytes of its string, then `...`. A character that is not a byte
  ends a string.
- **The inspector** ('hexinspector', `:Hex inspect`): rows at the bottom of the window with the
  values that start at the cursor, in 'hexendian' order: unsigned and signed integers of 1, 2, 4,
  and 8 bytes, `f32` and `f64`, the byte in binary and octal, and the UTF-8 character that starts
  there. A value that would run past the end of the file, or reach a character that is not a
  byte, is left out; on such a character the inspector shows `not a byte: U+20AC` in place of
  the values. The UTF-8 character is shown by the rule of `g8` ([§4.2](#42-the-screen)): itself
  only when it is printable and at least one column wide, and otherwise only its code point. With
  the cursor on the byte `60` at 0x18 of the example above and 'hexendian' set to `little`:

```
00000010: 03 00 3e 00 01 00 00 00 60 61 00 00 00 00 00 00  ..>.....`a......
 u8 96  u16 24928  u32 24928  u64 24928  f32 3.49e-41   bin 01100000  little-endian
 i8 96  i16 24928  i32 24928  i64 24928  f64 1.23e-319  oct 140  utf-8 ` U+0060
```

### 4.12 Diff

`guru -d --hex a.bin b.bin`, or `:diffthis` in hex windows, compares the bytes at equal offsets
(D20, P7).

- A row with differences shows DiffChange, a differing byte DiffText, and the bytes past the end
  of the shorter file DiffAdd. Rows without differences collapse into a summary row, as unchanged
  lines do in diff mode.
- `]c` and `[c` go to the next or previous run of differing bytes.
- `do` and `dp` copy a run from one buffer to the other by overwriting the same offsets. Past the
  end of the shorter file they add or remove bytes at the end, which 'hexshift' always allows.
- A character that is not a byte differs from every byte, and `do` and `dp` refuse a run that
  holds one.
- The windows show the same number of bytes in a row: the fewest that any of them would show by
  its width and its 'hexcolumns' (D31). So a row holds the same offsets in every window, collapsed
  rows match, and the windows scroll together by row. A change of width or of 'hexcolumns' in one
  of them sets the number again for all.
- `:diffupdate` compares again.
- A diff of hex windows and text windows together is refused.

---

## 5. Design

### 5.1 Overview

| Layer | Where | What it does |
|---|---|---|
| Hex code | `core/hex/` (new): `offset.rs` (`FileOffset`), `layout.rs`, `class.rs`, `number.rs`, `pattern.rs`, `ops.rs`, `format.rs`, `checksum.rs`, `inspect.rs`, `strings.rs`, `error.rs` | Pure functions from bytes and settings to rows, matches, values, and new bytes; no editor state |
| Editor | `core/editor/hex.rs` (the view, `:Hex`, motions, the frame), `core/editor/hex_edit.rs` (edits, registers, the 'hexshift' rule), `core/editor/hex_tests.rs` | Keys, commands, and state |
| Renderer | `ui/hex.rs` (new), called from `draw_window` | Draws a `HexFrame` |
| Worker | `app/hex.rs` (new) | Runs long jobs on a snapshot of the text, and can be cancelled |
| Diff | Byte runs in `core/diff/`, run by `app/diff.rs` | Hex diff (P7) |

A key in a hex window goes to the user's mappings, then to the hex keymap layer, then to the
parser, and the command it makes is run by `core/editor/hex.rs` or `hex_edit.rs`, which change the
buffer with ordinary transactions. Before each frame, `prepare_draw` builds a `HexFrame` for each
hex window, and `ui/hex.rs` draws it.

### 5.2 Byte buffers

- `Buffer::is_byte_buffer()` is true when 'binary' is set and the file's encoding is Latin-1. A
  binary read makes one, and hex mode needs one (D2).
- A buffer's **form** is how its text stands for its file's bytes: its *reading* (the encoding the
  text was decoded from, 'binary', the line ending and BOM the read found, and whether the final
  line break is in the text, [§5.3](#53-the-final-line-break)), and the options that decide how it
  is written ('fileencoding', 'fileformat', 'endofline', and 'fixendofline'). Undo files record
  the reading, and recovery data the whole form (P1).
- For a file buffer that is not a byte buffer, `:Hex on` asks the file service to read the file
  again with binary read options, as `:e ++bin` would, and sends an O(1) clone of the current text
  with the request; the service answers whether the new text equals it. When the answer arrives:
  - if the buffer changed after the request, the answer is dropped with a message;
  - otherwise the text is replaced outside the undo tree, the form is set from the read, the
    file's undo file is asked for as after any read, and the window turns hex mode on;
  - the undo history is kept under the rule of D23: when the texts are equal, the two readings
    differ only in their encoding and 'binary', both encodings write ASCII as one byte each (as
    UTF-8 and Latin-1 do and UTF-16 does not), and `UndoTree::is_ascii` finds only ASCII in the
    texts of every change the history holds. The text of every state of the history is then the
    same bytes in both readings. Otherwise the history starts anew. The check walks the tree once,
    as `UndoTree::validate` does;
  - the cursor stays on the same byte where the old reading shows its offset (UTF-8 text with
    Unix line endings and no BOM), and on the same line otherwise.
- The reload path (`reloaded()` in `core/editor/files.rs`) is not used: it makes a reload of up
  to 10,000 lines an undoable replacement, and undo would bring back the old text without its old
  form, which writes other bytes. P1 gives `:e ++bin`, `:e ++nobin`, and `:e ++enc`, which change
  the reading through that path, the rule of D23 too.
- An empty buffer without a file becomes a byte buffer by setting its form; it has no text to
  convert.
- While a hex window shows a buffer, nothing may change how its text becomes bytes (D25). The
  `:set` path refuses `nobinary` for the buffer before it changes anything, and `:e` in a window
  of the buffer refuses `++nobin` and `++enc`. Setting 'fileencoding', 'fileformat', or
  'fixendofline' is allowed, because a binary buffer's bytes do not depend on them (`save_format`
  takes the file's encoding and, after P1, Unix line endings when 'binary' is set, D24); setting
  'endofline' moves a line break in ([§5.3](#53-the-final-line-break)).
- Characters above U+00FF in a byte buffer, typed in a text window, keep the buffer from being
  written until they are removed, as today. Hex edits never add them: case mapping is
  ASCII-only, and `p` refuses them. Hex code turns a character into a byte with one function,
  which returns `None` above U+00FF and never casts with `as`, and each command does one of these:

| Command | With a character that is not a byte |
|---|---|
| Drawing, motions, marks, the jump list, Visual mode | One cell, like a byte: `??` in the hex pane and `?` in the text pane, in HexInvalid |
| `x`, `r`, `R`, `fill`, `set`, `change` | Remove or replace it like a byte |
| `y`, `d`, and the registers | Copy it into the register as it is; `p` in a hex window refuses it (D13) |
| Hex patterns (`/` in the hex pane, `:Hex find`, `grep`, `replace`) | Never match it; a Perl pattern in the text pane matches it as the character it is |
| The case operators; `:Hex strings` | Leave it alone; it ends a string |
| `<C-a>`, `<C-x>`, the bit operations, the formats but `raw`, checksums, `:Hex write`, `:{range}w` | Refuse the whole command before anything changes, with `HexError::NotByte` naming its address |
| `ga`, `g8`, the inspector | `ga` shows the character and `not a byte`; `g8` and the inspector say that it is not a byte |
| Hex diff | It differs from every byte; `do` and `dp` refuse a run that holds one |

### 5.3 The final line break

A binary read keeps a final 0x0A out of the text and sets 'endofline'. When a byte buffer is
first shown in a hex window with 'endofline' set, guru moves the line break into the text: it
appends `\n` to the text as a change outside the undo tree, keeps the modified state, turns
'endofline' off, and records in the buffer that its line break is in its text (D3). The buffer
writes the same bytes before and after.

This keeps undo correct. Every transaction in the undo tree was recorded on a text without that
line break, and its ranges end at or before that text's end. Applied to the same text with `\n`
appended, each change leaves the `\n` last, so every state in the tree is the state it was plus
`\n`, and with 'endofline' off it writes the bytes it wrote before with 'endofline' on. Edits made
later in hex mode can change or remove the `\n` like any other byte, and are undone like any other
change.

The alternative, a virtual last byte, would need every reader of the bytes (drawing, motions,
search, yanks, the inspector, checksums, strings, diff) to add it, and every edit that touches it
to change an option that undo does not restore.

The argument covers a history recorded before the move. A history recorded after it already holds
the `\n`: if a read replaced the text with one whose line break is in 'endofline', and that line
break moved in afterwards, every state from before the read would gain a 0x0A it never had. So
once a buffer's line break is in its text, it stays there:

- 'endofline' stays off. Setting it means, as in Vim, that every state is written with one more
  line break; guru moves that line break into the text in the same way, so the 0x0A it adds shows
  as the last byte. Like setting the option, that is not an undo step.
- Every later read of the file into the buffer as bytes (a reload after a change outside guru,
  `:e!`, and recovery's read) moves the new text's line break in before that text replaces the old
  one, so that the reload's undo step goes from one moved text to another. A read in another form
  (`:e ++nobin`, or `:e ++enc` with another encoding) ends the move: the new reading keeps a final
  line break in 'endofline', so the two readings differ in more than their encoding and 'binary',
  the history starts anew (D23), and the buffer's record of the move is cleared.
- `:set nobinary` is refused in the buffer (D25): a text buffer with 'fixendofline' would write
  another line break after the moved one. `:e ++nobin` reads the file again as text.
- The saved text of changed bytes ([§5.8](#58-drawing)) gets the same `\n` (P6), so the last byte
  of an unchanged file does not show as changed.
- A text window on the same buffer shows the moved line break as an empty last line. The bytes
  are the same.
- The move is a text change and a change of form, and the recovery journal records both (P1),
  so recovery reproduces it.

Undo files record whether the line break was in the text (P1). The persistence service checks the
undo file's text hash against the buffer's text as it is; or with `\n` appended, when the history
was made after a move and the buffer has not moved yet, in which case the core moves the line
break in before it installs the history; or without its last `\n`, when the history was made
before a move and the buffer has moved, which the argument above allows. `undo_read` drops an
answer for a revision that is no longer the buffer's, and the move is a change of revision, so the
core moves the line break before it asks for the undo file of a file read into a hex window, and
asks again when the line break moves while an undo file is being read.

### 5.4 Offsets, rows, and the cursor

- `FileOffset`, a `u64` newtype, is a byte's offset in the file, which in a byte buffer is its
  character's index. Hex code converts it to a `ByteIdx` at its boundary with
  `Text::char_to_byte`, and back with `Text::byte_to_char`, in O(log n), as text code converts to
  `CharIdx` at ropey's boundary.
- `Window` gains `hex: Option<HexView>`, which 'hex' reads and sets:

```rust
/// A window's hex mode: the pane its cursor is in, and what it shows.
pub struct HexView {
    pane: Pane,        // Hex or Text
    nibble: Nibble,    // High or Low: the digit that R and i type next in the hex pane
    want: Option<u16>, // the column that j and k keep
    top: FileOffset,   // a byte of the first row shown
}
```

- **One cursor.** A hex window's cursor is the window's text cursor; in a byte buffer its
  character index is its offset. Every path that moves cursors then moves it: edits through
  `ChangeSet::map_position`, other windows' edits through `map_other_windows`, undo, marks, and
  jumps, so two windows of one buffer never disagree about it. `map_other_windows` also moves a
  hex window's `top` through each change, as it moves a text window's top line.
- Row `r` holds the bytes from `r × c` up to `(r + 1) × c`, where `c` is the window's number of
  columns ([§4.2](#42-the-screen)); users count rows from 1. The frame builder rounds `top` down
  to the start of its row and scrolls so that the cursor's row is in view. When the number of
  columns changes, the cursor's byte and the top row's first byte stay in view.
- **The cursor's rule.** In Normal and Visual mode the cursor is on a byte (its offset is less
  than the length) or at offset 0 in an empty buffer; in Insert and Replace mode it may also be
  at the length. Line breaks are bytes like any other. `Editor::cursor_is_valid`, which `handle`,
  `open`, and `run_startup_commands` ensure, keeps its rule for text windows and gets this one for
  hex windows: a position on a character boundary whose offset obeys the rule above. Grapheme
  clusters do not apply: each character is one cell. Marks, jumps, the change list, `'[` and `']`,
  and text windows keep working in text positions.
- A change from another window can leave a hex window's cursor at the end of the buffer, past its
  last byte; the window's cursor goes back to the last byte when the window is drawn or entered.
  `nibble` is `High` except while the current window types a byte in Insert or Replace mode
  (D26), and it goes back to `High` on anything else.
- `:Hex off`, `:set nohex`, and a window that switches to a buffer it shows as text move the
  cursor off a line break and onto a grapheme boundary, as the Normal-mode rule of text windows
  requires.
- Scrolling works in rows: `core/editor/view.rs` gets row forms of `scroll_to_cursor` and the
  scroll commands, using the window's height less the inspector's rows. 'scrolloff' counts rows.
- **Addresses** are offsets plus 'hexoffset', computed in `u64` with checked arithmetic. A file
  is at most `[files] max_file_size_mib` and 'hexoffset' at most 2⁶³ − 1, so no address shown
  can overflow, and `:Hex goto` turns an address below 'hexoffset' or past the last byte into
  `HexError::Address` rather than an offset.

### 5.5 Keys and edits

- **Routing.** In a hex window a key goes to the user's mappings, then to the hex keymap layer,
  whose default maps `<Tab>` to `hex.pane`, then to the parser. The parser knows the pane: in the
  hex pane, `r`, `f`, `F`, `t`, and `T` read two hex digits as their byte, and Insert and Replace
  mode read hex digits. `core/editor/hex.rs` runs motions in bytes and rows, and
  `core/editor/hex_edit.rs` runs operators, puts, and edits; both refuse what
  [§4.6](#46-keys-refused-in-hex-windows) refuses.
- **Edits.** Each command becomes one `Transaction` of `Edit`s in `ByteIdx`, converted from
  `FileOffset` ranges, with the cursor before and after it; an Insert or Replace session is one
  undo step. So undo, redo, `.`, macros, the journal, and undo files work without hex code. A
  command that keeps the length, however many bytes it changes, is one overwrite of the span from
  its first changed byte to its last (for a block, from the block's first byte to its last), so
  that its size is bounded by the span and never grows with the number of bytes changed.
- **Overwrites.** `ChangeSet::map_position` moves a position inside a replaced range to the
  range's start, which would send marks, other windows' cursors, and the jump and change lists to
  the start of every `:Hex xor`. An `Edit` can be an *overwrite*: its new text has as many
  characters as the range it replaces, and a position inside it keeps its character offset,
  converted back to a text position in the new text. The inverse of an overwrite is one; the undo
  tree keeps the flag, and undo files record it (P1), so undo and redo keep the positions too.
  Text edits are not overwrites, so text windows behave as before.
- **The 'hexshift' rule** is one function, which every edit calls before it changes anything. A
  change that ends at the end of the file can only add or remove bytes there:

```rust
/// Whether replacing `range` with `len` bytes leaves every other byte at its offset.
fn keeps_offsets(range: Range<FileOffset>, len: u64, size: FileOffset) -> bool {
    range.end.get() - range.start.get() == len || range.end == size
}
```

- **Case.** The case operators map ASCII letters only, so that a Latin-1 byte never becomes a
  character outside Latin-1 (Unicode maps `ÿ` to U+0178 and `ß` to `SS`).
- **Registers.** A yank stores the bytes' characters, charwise. A put converts the register's
  characters to bytes and refuses any above U+00FF. In a hex window a register name that is
  missing means the unnamed register whatever 'clipboard' says, and the clipboard registers `+`
  and `*` take and give only ASCII text (D13); the check runs before the yank, delete, or put
  changes anything.
- **Numbers.** `<C-a>` and `<C-x>` read a group as an unsigned integer in 'hexendian' order, add
  with wrapping, and write it back as one overwrite. The group is the one the window shows: the
  'hexgroup' bytes from the cursor's offset rounded down to a multiple of 'hexgroup', since rows
  start at multiples of the number of columns, which is a multiple of 'hexgroup'. A short last
  group, or the part of a group that a Visual selection covers, is a number of its own width
  (D27).
- **Digits.** Insert and Replace mode in the hex pane type a digit at a time (D26,
  [§4.5](#45-editing)). Each digit is one overwrite of one byte, or the insertion of a byte whose
  low nibble is 0, and the session keeps, as Vim's Replace mode does, the bytes it replaced, so
  that `<BS>` can put them back a digit at a time.

### 5.6 Search

- `core::hex::pattern` parses a hex pattern into items (a byte, a nibble pattern, any byte, a
  quoted string, a repetition) and compiles it to Perl syntax: `\x{hh}` for a byte, a class for a
  nibble pattern (`d?` is `[\x{d0}-\x{df}]`, and `?f` lists its sixteen bytes), `[\x{00}-\x{ff}]`
  for any byte (`.` would miss 0x0A), and `{n,m}` for a repetition. The result goes through
  `search::validate` and `Pattern::new` like every pattern, with exact case, so guru keeps one
  regex engine and one dialect.
- The parser bounds what it compiles (D7): at most 65,536 items; repetition counts from 1 to
  65,535 (`n` may be 0 when `m` is not); no empty quoted text; and at least one item that must
  match a byte, so that no hex pattern matches an empty string. The regex engine's own size limit
  would already stop a pattern such as `??{10000000}`, but only as a compile error that does not
  say why; the bounds give `HexError::Pattern` with the column, before anything is compiled. A
  pattern within the bounds whose compiled form still exceeds the engine's limit is refused as
  `HexError::Pattern` too.
- The compiled pattern runs over the search cache's contiguous copy of the text, and each match's
  `ByteIdx` range converts to a `FileOffset` range.
- `:Hex grep` and `:Hex replace` take the matches that do not overlap, from the start of the
  range, as `:s` does. Since a hex match holds at least one byte, each step moves on.
- The last search pattern becomes the compiled Perl pattern, so `n` and `N` work in either pane
  and in text windows. The typed hex pattern goes into a new `HistoryKind`.
- For 'hlsearch', the frame builder searches the visible bytes with a margin, limited as the
  renderer limits its search of text windows today (50 lines' worth, at most 1 MiB).

### 5.7 Background jobs

- `:Hex checksum`, `:Hex strings`, and `:Hex grep` over more than 16 MiB, and the `:Hex` edits
  (the bit operations, `fill`, and `replace`) over more than 16 MiB, run in the hex worker. The
  core sends `Effect::HexJob` with an O(1) clone of the text, the job, its target, and the
  buffer's revision. A target is a byte range, or a block given by its rows and its columns, never
  a list with a range for each row, which for a block over 100 MiB would be millions long. The
  worker runs the job with `spawn_blocking`, checks a cancel flag between chunks, and answers
  with `ServiceMessage::HexJobDone`. CTRL-C sends `Effect::HexJobCancel`, and the status line
  shows the job while it runs.
- Hex jobs follow the conventions of `:grep` and `:make` (D29):
  - At most one hex job runs at a time. A command that needs the worker while one runs is
    refused with `HexError::Busy`.
  - An edit job holds typed keys until it ends, as keys wait for a job that `:normal` waits for
    (`commands_hold_input`). The screen keeps drawing, and CTRL-C stops the job and drops the keys
    typed meanwhile (`interrupt_commands`). A job that only reads (checksums, strings, grep) lets
    typing go on, as `:grep` does.
  - A job that `:normal`, `:ldo`, or a line of commands starts is waited for through
    `waiting_job`, as `:grep`'s is; so is one that a macro or a mapping starts, so that the keys
    after it see its result.
  - Unloading the job's buffer, or closing the window whose location list the job fills, stops
    the job. Quitting sets the cancel flag and waits for the task, which ends within a chunk, as
    the app stops its other jobs (`stop_all` in `app/jobs.rs`).
- A result names the revision it was computed from. An edit job's new bytes are applied, as one
  undo step, only if the buffer is still at that revision; otherwise they are dropped with
  `HexError::Stale`. Because typed keys wait, only a change from outside the keyboard, such as a
  reload or an agent's edit, can come in between.
- An edit that keeps the length is one overwrite of its span ([§5.5](#55-keys-and-edits)). A
  `replace` that changes the length makes one edit per match, up to 10,000 matches, and beyond
  that one edit of the span from the first match to the last, so that no transaction holds an
  edit for each of millions of matches.
- `:Hex grep` and `:Hex strings` keep at most 100,000 entries (`HEX_LIST_LIMIT`), and stop when
  they have that many, with a message that says so, as `:grep` stops at its output limit
  (`[grep] output_limit_mib`). An entry's text is at most 200 bytes: for `grep`, the match's
  address and at most its first 16 bytes in hex; for `strings`, the start of the string.
- An edit may change at most 256 MiB, because its undo step holds the old and the new bytes, each
  up to twice its size in the rope. Larger edits are refused.
- Smaller jobs run at once in the core, as searches that are part of a command do (AGENTS §9,
  §10.1). `/`, `n`, `N`, and `:Hex find` always run in the core.
- The thresholds and the limits are constants; the thresholds are measured by the benchmarks in
  P5 (D16).

### 5.8 Drawing

- `prepare_draw` skips syntax highlighting for hex windows and builds a `HexFrame` for each one:
  each visible row's address, and for each byte its value, class, and flags (cursor, mirror,
  Visual, match, changed, diff), with the inspector's values. `Editor::hex_frame` returns it.
  Building it takes one O(log n) seek to the top row, then O(rows × columns).
- `ui/hex.rs` draws a frame: it maps classes and flags to theme groups and writes the cells, and
  never reads the buffer. The hex pane holds only hex digits and the text pane only the characters
  of [§4.2](#42-the-screen), so no byte of the file reaches the terminal as itself unless it is
  printable.
- For changed bytes, the buffer keeps an O(1) clone of its text as it was last read or written
  whole to its own file, `Buffer::saved_text()`, and the frame builder compares the visible bytes
  with it at the same offsets. When the final line break moves into the text, the saved text gets
  the same `\n` ([§5.3](#53-the-final-line-break)). Writing part of the buffer, or writing it to
  another file, leaves the saved text alone.
- The frames of the windows of a hex diff have the same number of columns, the fewest that any
  of them would have alone (D31); the layout of each is computed with that number as its most.
- New `Group` variants, with default links in `DEFAULT_LINKS`:

| Group | Default link | Used for |
|---|---|---|
| HexOffset | LineNr | Addresses |
| HexNull | NonText | 0x00 |
| HexPrintable | Normal | 0x21 to 0x7E |
| HexSpace | Whitespace | 0x09 to 0x0D, and 0x20 |
| HexControl | SpecialKey | 0x01 to 0x08, 0x0E to 0x1F, and 0x7F |
| HexHigh | Constant | 0x80 to 0xFF |
| HexCursor | MatchParen | The cursor's byte in the other pane |
| HexChanged | Changed | Bytes changed since the last read or write |
| HexInvalid | Error | Characters that are not bytes |

  `runtime/themes/vim/generate.vim` lists them in `s:screen`, as
  `the_vim_theme_script_lists_every_group` requires. The script writes a group only when Vim has
  it (`s:Group` reads `hlget()`), and Vim has none of these, so the generated themes do not
  change, which `tests/vim_themes.rs` confirms. guru's own themes (`dark`, `light`, `ansi`) get
  entries where a link does not suit them. The groups other than HexPrintable, which links to
  Normal and is plain by design, join the list that
  `every_built_in_theme_parses_at_every_depth_and_styles_every_group` requires every built-in
  theme to style at every color depth; a Vim scheme that leaves one plain goes on that test's
  list of exceptions with its reason, as lunaperche's identifiers do.

### 5.9 Public items

These public items need approval (AGENTS §5.2). Everything used only inside a module stays
private.

| Item | Where | Why |
|---|---|---|
| The `core::hex` module: `FileOffset`, `HexLayout`, `HexRow`, `ByteClass`, `HexPattern`, `parse_number`, `parse_address`, `parse_bytes`, `BitOp`, `Format`, `Checksum`, `Inspection`, `find_strings`, `HexError` | `core/hex/` | The editor, the renderer, the worker, benchmarks, and fuzz targets use them |
| `HexView`, `Pane`, `Nibble`, and `Window::hex` | `core/layout/window.rs` | Window state that the editor and the renderer read |
| `HexFrame` and `Editor::hex_frame` | `core/editor/hex.rs` | What the renderer draws |
| Ten `OptionId` variants | `core/options/mod.rs` | The options of [§4.3](#43-options) |
| Nine `Group` variants | `core/theme/mod.rs` | The groups of [§5.8](#58-drawing) |
| `NamedAction::HexToggle` and `NamedAction::HexPane` | `core/keymap/mapping.rs` | Mappable actions |
| `Effect::HexJob`, `Effect::HexJobCancel`, `ServiceMessage::HexJobDone`, and their job, target, and result types | `core/event.rs` | The worker's messages |
| `Args::hex` and `EditorConfig::hex` | `app/args.rs`, `core/editor/mod.rs` | `--hex` |
| `Buffer::is_byte_buffer`, `Buffer::saved_text`, and the buffer's record that its final line break is in its text | `core/buffer.rs` | Byte buffers, changed bytes, and [§5.3](#53-the-final-line-break) |
| Overwrites: a flag on `Edit` that `Transaction`, `ChangeSet`, and the undo tree keep, and its rule in `ChangeSet::map_position` | `core/text/`, `core/undo.rs` | Marks and cursors keep their offsets through hex edits ([§5.5](#55-keys-and-edits)) |
| `UndoTree::is_ascii` | `core/undo.rs` | Keeping a history across a change of reading (D23) |
| The reading, the place of the final line break, a text hash, and overwrites in `UndoSave` and `UndoLoad`, the text in `UndoSave`, and undo file format 2 | `core/event.rs`, `persist/undo.rs` | P1 |
| The form in `SnapshotHeader` and `FoundRecovery`, a form record in the journal, and recovery format 2 | `persist/format.rs`, `core/event.rs`, `core/editor/recovery.rs` | P1 |
| A text to compare with in the file service's read request, and the comparison in its answer | The file service's messages | `:Hex` reading a file again |
| `Error::Hex` | `src/error.rs` | `HexError` joins the crate's error, as `MotionError` does |

`WriteSpec`, which gets a byte range beside its range of lines for `:Hex write` and
`:{range}w` in hex windows, and the option table's `Rule`, which gets a set of numbers for
'hexgroup', are private to their modules and need no approval.

### 5.10 Contracts

| Where | Contract |
|---|---|
| `HexLayout::new` | Requires a group of 1, 2, 4, or 8 bytes and at most 256 columns; ensures that the columns it chooses are a positive multiple of the group and that a row fits the width, or is one group wide |
| `HexLayout::row_of` and `HexLayout::first_of` | Ensures that `first_of(row_of(o)) <= o < first_of(row_of(o) + 1)` |
| `FileOffset` and `ByteIdx` conversions | Require an offset no larger than the text's length in characters |
| Every hex edit | Ensures, with 'hexshift' off, that the text's length changes only through edits that end at the end |
| Bit operations, filling, and case | Ensure that the length does not change |
| An overwrite `Edit` | Requires that its new text has as many characters as the range it replaces |
| `HexPattern::compile` | Ensures that the result passes `search::validate` and that the pattern it came from must match at least one byte |
| Formatting and parsing each format | `test_ensures` that parsing what formatting gives returns the bytes |
| The move of the final line break | Requires a byte buffer with 'endofline' set whose line break is not yet in its text; ensures that the text ends with `\n`, that 'endofline' is off, that the buffer records the move, that the modified state did not change, and (from P6) that the saved text ends with `\n` |
| `Editor::cursor_is_valid` | Its rule for hex windows ([§5.4](#54-offsets-rows-and-the-cursor)); `handle`, `open`, and `run_startup_commands` keep ensuring it, so every command in a hex window is checked |
| The frames of a hex diff | `test_ensures` that their numbers of columns are equal |

Each `requires` gets a case in `tests/release_contracts.rs`. Where a violated precondition would
make a body index out of range, the body repeats the check, reports it with
`core::violation::report`, and returns an error or clamps (AGENTS §7.1).

### 5.11 Errors

`HexError`, a `thiserror` type in `core/hex/error.rs`, becomes a variant of `guru::Error`
(`Error::Hex`), as `MotionError` and `ObjectError` are, so `tests/error_types.rs`
(`every_error_type_converts_into_the_crate_error`) passes without an entry in `NESTED`. Its
messages are lowercase without trailing punctuation (AGENTS §6.1), and no hex error ends the
editor or loses a buffer.

| Variant | Example message |
|---|---|
| `Pattern { pattern, column, reason }` | `bad hex pattern "de a": incomplete byte at column 4`; `bad hex pattern "00{0}": it matches no bytes`; `bad hex pattern "00{70000}": more than 65535 repetitions at column 3` |
| `Number { text }` | `bad number "0x1g"`; `bad number "0x10000000000000000": too large` |
| `Address { address, first, last }` | `address 0x5000 is outside the file (0x0 to 0x3fff)` |
| `Bytes { text, column }` | `bad byte list "0g": not a hex digit at column 2` |
| `Shift` | `inserting or deleting bytes moves the bytes after them: set 'hexshift'` |
| `NeedsFile` | `hex mode needs a file or an empty buffer` |
| `NotHexWindow { subcommand }` | `:Hex xor needs a hex window` |
| `Modified` | `buffer is modified: write it, or use :Hex! to discard the changes` |
| `Locked { what }` | `cannot reset 'binary' while a hex window shows the buffer: use :Hex off first`; `cannot reset 'binary' after the last line break moved into the text: use :e ++nobin` |
| `NotByte { offset }` | `the character at 0x12 is not a byte` |
| `RegisterNotBytes { index }` | `register holds a character that is not a byte (at 12): use :Hex put utf8` |
| `ClipboardYank` | `the clipboard takes text, and these bytes are not: use :Hex yank {format} +` |
| `ClipboardPut` | `the clipboard's text is not ASCII: use :Hex put utf8 + or :Hex put raw +` |
| `Utf8 { offset }` | `bytes are not valid UTF-8 at 0x12` |
| `Format { format, line, column }` | `bad c text at line 3, column 7` |
| `TooLarge { bytes, limit }` | `an edit of 300 MiB is larger than the limit of 256 MiB` |
| `Busy` | `a hex job is running: wait for it, or stop it with CTRL-C` |
| `Stale` | `the buffer changed while the job ran: nothing was changed` |
| `Unavailable { what }` | `J is not available in hex windows`; `:Hex insert does not take a block` |

---

## 6. Security

| Threat | Handling |
|---|---|
| A file's bytes reach the terminal | The hex pane shows hex digits, and the text pane printable ASCII or Latin-1 and `.` for everything else. The inspector and `g8` show a character only when `is_unprintable` is false for it and it is at least one column wide, and otherwise its code point (`U+202E`), so that neither bidirectional controls, format characters, nor combining marks reach the terminal; strings in the location list are printable ASCII. A property test checks that no frame of arbitrary bytes holds a control character |
| Hostile input to new parsers | Hex patterns, numbers, addresses, byte lists, formats, and `:Hex` arguments return `Result` and have fuzz targets. A hex pattern has at most 65,536 items and repetitions of at most 65,535, matches at least one byte, and becomes a Perl pattern that the usual validation, size limit, and backtrack limit bound. Numbers and addresses use checked arithmetic |
| Data loss | Every edit can be undone, and keeps marks where they were (overwrites). P1 keeps undo files, recovery, and reads in another form from applying a history or a text to a text decoded differently. A hex window's buffer keeps its form (D25). `:Hex` refuses a modified buffer unless told to discard it, and `:Hex write` refuses to replace a file without `!` and writes exactly the range's bytes through the safe-write path |
| The system clipboard | Other programs read it as UTF-8 text, and some cut it at a NUL, so hex windows put on it only ASCII text or bytes written as text (hex, base64, and the other formats), and take from it only ASCII (D13). No NUL, escape sequence, or byte above 0x7F leaves guru through it from a hex window |
| Memory exhaustion | Files above `[files] max_file_size_mib` are refused as today; edits over 256 MiB are refused; an edit's transaction is bounded by its span; `:Hex grep` and `:Hex strings` keep at most 100,000 entries of at most 200 bytes; one hex job runs at a time; jobs over 16 MiB run in the worker and can be cancelled |
| Remote files | Reading and writing go through the environments, as for text; hex mode adds no process and no protocol |
| External programs | None. xxd runs only in tests |

---

## 7. Responsiveness and Performance

| Operation | Cost | Where |
|---|---|---|
| Drawing a hex window | One O(log n) seek, then O(rows × columns); changed bytes take one more seek, into the saved text | The core, each frame |
| A motion | O(log n); `w`, `b`, `e`, `W`, `B`, and `E` scan until they find a string, as a search scans | The core |
| An edit | One transaction: O(log n) plus the bytes it changes; an overwrite maps each position inside it in O(log n) | The core |
| `/`, `?`, `n`, `N`, `:Hex find` | A linear scan of the cached copy, bounded by the backtrack limit | The core, as text search |
| Checksums, strings, `:Hex grep`, the bit operations, `fill`, `replace` | Linear; the lists stop at 100,000 entries | The core up to 16 MiB, the worker above |
| `:Hex` reading a file again | A read, with the comparison in the file service, and one walk of the undo tree (D23) | The file service; the core |
| Hex diff | A linear comparison | The diff worker |

A byte from 0x80 to 0xFF takes two bytes in the rope, so a byte buffer takes up to twice the
file's size in memory, as with `-b` today, and the search cache's limits apply to it.

P8 adds the benchmarks `hex_draw` (a frame near the end of a 100 MiB byte buffer), `hex_motion`
(`G`, `go`, and `w` across 100 MiB), and `hex_search` (a hex pattern with wildcards over
100 MiB), and measures keystroke to frame in a hex window through the pseudo-terminal, against
NFR-1.

---

## 8. Phases

Each phase is one pull request that passes the six verification commands, and each of P2 to P7
adds its part of the help page `runtime/doc/hex.md`.

| Phase | Size | Needs |
|---|---|---|
| P0. Decisions | S | — |
| P1. Representation safety | L | P0 |
| P2. The view and navigation | L | P1 |
| P3. Editing | L | P2 |
| P4. Search | M | P2 |
| P5. Ex commands and background work | M | P3, P4 |
| P6. The inspector, checksums, strings, and changed bytes | M | P5 |
| P7. Hex diff | M | P3 |
| P8. Finishing | S | P2 to P7 |

### P0. Decisions (S)

*Work:* The maintainer settles D1 to D32, approves the public items of
[§5.9](#59-public-items) and the format changes of P1, and agrees to adding `xxd` to CI and to
the devcontainer.

*Done when:* [§11](#11-decisions) records the answers, and the status says that P1 can start.

### P1. Representation safety (L)

*Work:*

- Undo files (format 2) record the reading they were made for ([§5.2](#52-byte-buffers)),
  whether the final line break was in the text, the BLAKE3 hash of the text, and which edits are
  overwrites. `UndoSave` carries an O(1) clone of the text, and the persistence service hashes it,
  away from the loop. A load requires the same reading and checks the hash as
  [§5.3](#53-the-final-line-break) says, the core moving the line break in first where the
  history needs it; the core moves the line break before it asks for the undo file of a file read
  into a hex window, and asks again when the line break moves while an undo file is being read.
  Undo files of format 1 are not loaded (D21), and a message says so.
- Recovery data (format 2) records the buffer's form, and `FoundRecovery` carries it to the core.
  The journal gets a form record, written when the form changes in a buffer that has recovery
  data. When the recorded reading differs from the buffer's, the recovery question says so (`It
  was made for a binary reading of the file, which Recover reads again`), and Recover and Show
  differences first read the file again with the recorded read options, as `:e ++bin` or `++enc`
  would, so that the diff compares texts of one reading; Open without recovering and Delete it
  leave the buffer as it was read. Recovery then sets the recorded options, moves the final line
  break in if it had been, and only then replaces the text as one undo step, so that undoing the
  recovery gives back the file's bytes. `:recover` does the same without asking. A file that no
  longer exists gets the recorded form without a read. Format 1 data still recovers as it does
  today.
- `save_format` writes a binary buffer with Unix line endings whatever 'fileformat' says (D24).
- A read that changes a buffer's reading (`:e ++bin`, `:e ++nobin`, `:e ++enc`) keeps the undo
  history only under the rule of D23, checked with `UndoTree::is_ascii`; otherwise the history
  starts anew, and the message says so.
- `Buffer::is_byte_buffer`; the move of the final line break as an editor operation, with its
  record in the buffer and the rules of [§5.3](#53-the-final-line-break) for later reads,
  'endofline', and `:set nobinary`; overwrites on `Edit`, with their rule in
  `ChangeSet::map_position`, kept by the undo tree, for P3.

*Tests:*

- An undo file made for a `-b` reading is not loaded into a UTF-8 reading of the same file, nor
  the other way round, nor after `:e ++enc=latin1`, also when the file is ASCII text and the two
  texts are equal. Each of these tests fails before the change, when the history applies and
  undo makes wrong text or other bytes.
- An undo file written after the line break moved is loaded when the file is read again, into a
  text window and into a hex window; one written before the move is loaded after it; and a move
  while an undo file is being read does not lose it.
- Recovering a buffer read with `-b`, a Latin-1 buffer, a buffer with CRLF line endings whose
  'fileformat' changed before the crash, and a buffer with a BOM writes the bytes the session
  would have written, and undoing the recovery gives back the file's bytes. So does recovering
  the data of a `-b` session into a buffer read as UTF-8, which reads the file again first; Show
  differences then compares texts of the same reading.
- `:set fileformat=dos` in a `-b` buffer writes LF line endings (D24); this test fails before the
  change.
- `:e ++bin` keeps an ASCII history and starts a history that holds `é` anew (D23).
- A reload, after a change outside guru, of a buffer whose line break moved brings the new line
  break in too, and undoing the reload gives back the old bytes.
- Positions inside an overwrite keep their offsets, also through undo and redo and after an undo
  file is loaded; a position inside an ordinary replacement moves to its start, as today.
- Format 1 recovery data still recovers, and format 1 undo files are not loaded.
- The fuzz targets for tampered undo files and hostile recovery data cover the new fields, and
  release-contract cases cover the new `requires`.

*Done when:* the tests pass, and `runtime/doc/undo.md`, `runtime/doc/recovery.md`, and 'binary'
in `runtime/doc/options.md` say what undo files and recovery data record, when a history is kept
across a change of reading, and how binary buffers are written.

### P2. The view and navigation (L)

*Work:*

- `core/hex/`: `FileOffset`, the layout, byte classes, and numbers and addresses, with checked
  arithmetic.
- The options 'hex', 'hexcolumns', 'hexgroup', 'hexendian', 'hexupper', 'hexoffset', 'hextext',
  and 'hexwordlength'. The option table's private `Rule` gets a set of numbers, so that
  'hexgroup' takes only 1, 2, 4, and 8 from `:set`, `:setlocal`, and `[editor]` alike.
- `HexView`, with one cursor ([§5.4](#54-offsets-rows-and-the-cursor)); the hex rule of
  `Editor::cursor_is_valid`, and the cursor moved off a line break when hex mode ends; `:Hex`
  with `toggle`, `on`, `off`, `pane`, and `goto`, and `:Hex!`, in `SUBCOMMANDS` with their help
  tags, and `hex` and `text` completed after `pane`; `--hex`; `<Leader>x`, `hex.toggle`, and
  `hex.pane`; the buffer's memory of hex mode; reading a file as bytes when it opens in a hex
  window.
- Byte buffers and reading again ([§5.2](#52-byte-buffers)), with the comparison in the file
  service and the history kept by D23; the refusals of D25; the final line break moved in when a
  hex window first shows a byte buffer.
- The keys of [§4.4](#44-moving); `<C-g>`, `ga`, and `g8`, with the display rule of
  [§4.2](#42-the-screen); the mouse; scrolling by rows.
- `HexFrame`, `Editor::hex_frame`, and `ui/hex.rs`; the theme groups, their links, the list in
  `generate.vim`, the list of groups every built-in theme must style, and guru's own themes; the
  status line.
- The editing keys of hex windows are refused until P3.
- No language server is started for a byte buffer (D32).
- `xxd` in CI (`build-and-test.yml`) and in `.devcontainer/Containerfile`, and the differential
  test `tests/hex_xxd.rs`, which without `xxd` skips with a `NOTICE:` line locally and fails in CI
  (`CI` set), as `tests/diff_vim.rs` does without `vim`.

*Tests:* unit tests of the layout, classes, numbers, and addresses, with 'hexoffset' at 0, near
2⁶³ − 1, and above the address asked for; the xxd test; editor tests of every key of
[§4.4](#44-moving) with counts, at the first and last byte and row, and in empty and one-byte
buffers; the cursor on a line break in a hex window and off it after `:Hex off`; a text window
and a hex window of one buffer, with the cursor of each after the other's edits; `:Hex` on each
kind of buffer; each refusal of D25, from the hex window and from a text window of the same
buffer; `hexgroup=3` refused from `:set` and from `[editor]`; `25go` and `:Hex goto` with and
without 'hexoffset'; `ga` and `g8` on a combining mark, U+202E, and a character that is not a
byte; completion of `:Hex`; `every_guru_subcommand_has_a_help_tag`; snapshots; the
printable-frame property; the theme tests, and `tests/vim_themes.rs` showing the committed Vim
themes unchanged; `fuzz_hex_number`; release-contract cases; end to end, `guru --hex`, moving,
and `:Hex` on a text file and back.

*Done when:* a file can be viewed and navigated in hex mode in every environment, and the xxd
test passes in CI.

### P3. Editing (L)

*Work:* 'hexshift' and the rule of [§5.5](#55-keys-and-edits); overwrites for every edit that
keeps the length; the keys of [§4.5](#45-editing), with Visual mode and text objects; Insert and
Replace mode in both panes, a digit at a time (D26); registers and the clipboard (D13); ASCII case
mapping; `<C-a>` and `<C-x>` on the groups shown (D27); characters that are not bytes
([§5.2](#52-byte-buffers)); `.` and macros; the refusals of
[§4.6](#46-keys-refused-in-hex-windows); `:%s` and `:{range}w` in hex windows, the latter through
`write_buffer` with a byte range and no line break after it, and the other line commands
refused.

*Tests:* the model test ([§9](#9-test-plan)); editor tests of every key with counts and with
'hexshift' on and off; `R` over a byte and past the end, `<BS>` after one and after two digits,
and `<Esc>` after one digit, in Replace and in Insert mode; `<C-a>` on an aligned group, a short
last group, and a group a selection covers in part, in both byte orders; marks, another window's
cursor, and the jump list inside an overwrite, through undo and redo; each row of the table of
characters that are not bytes; dot repeat and macros; undo and redo with the cursor's positions;
registers through the fake clipboard with 'clipboard' set to `unnamedplus`: `y` and `p` leave the
clipboard alone, `"+y` of bytes is refused and of ASCII allowed, and `"+p` of text with `é` is
refused; `:'<,'>w {file}` writing exactly the selected bytes and leaving the buffer modified;
snapshots of a half-typed byte and of Replace mode; release-contract cases; end to end, editing
and writing byte-exact, `guru -R --hex` refusing `:w`, and recovery after SIGKILL giving the
exact bytes.

*Done when:* every edit is exact and can be undone, and the model test passes.

### P4. Search (M)

*Work:* hex patterns (`core/hex/pattern.rs`), with the bounds of D7; `/` and `?` by pane; search
offsets; `n`, `N`, `*`, `#`, `gn`, and `gN`; 'hlsearch' and 'incsearch' in both panes; the
history of hex patterns; `:Hex find` and `:Hex grep`, in `SUBCOMMANDS` with their help tags.

*Tests:* parsing and compiling, with every compiled pattern checked against a reference matcher
that works on bytes; patterns at and over each bound, empty ones, `""`, and ones whose every item
may repeat zero times; `fuzz_hex_pattern`; editor tests of matches across rows, on the last byte,
with and without 'wrapscan', with offsets, and from each pane; `:Hex grep` of overlapping
matches; snapshots of matches.

*Done when:* searches in both panes find exactly the bytes the reference matcher finds.

### P5. Ex commands and background work (M)

*Work:* the remaining `:Hex` subcommands of [§4.8](#48-ex-commands), each in `SUBCOMMANDS` with
its help tag, with formats completed after `yank` and `put` and file names after `read` and
`write`; an `AddressContext` for hex windows (rows, the bytes of a Visual range, and a block's
rows and columns for the commands of D28); byte lists; the formats of [§4.10](#410-formats)
(`core/hex/format.rs`); `:Hex write` through `write_buffer` with a byte range; the hex worker
(`app/hex.rs`, `Effect::HexJob`, `Effect::HexJobCancel`, `ServiceMessage::HexJobDone`), with the
rules of D29 and the list limit; the thresholds (D16), measured.

*Tests:* bit operations, byte lists, and formats (round trips and known texts); `fuzz_hex_bytes`,
`fuzz_hex_formats`, and `fuzz_hex_command`; editor tests of each subcommand with and without a
range, under the 'hexshift' rule, each one undo step; each block command, with a key that starts
again in each row, and the other subcommands refusing a block; worker tests of a cancelled job, a
job whose buffer changed, an edit over the limit, a second job refused while one runs, an edit
job holding typed keys and CTRL-C dropping them, a job inside `:normal` and inside a macro waited
for, unloading the buffer and quitting stopping a job, and `:Hex grep ??` over 100 MiB stopping
at 100,000 entries; a `replace` of more than 10,000 matches that change the length as one edit;
file scenarios for `:Hex read` and `:Hex write` of a range and of a block, on this machine and
remote, writing exactly the bytes and leaving the buffer's modified state alone.

*Done when:* every subcommand of [§4.8](#48-ex-commands) but `checksum`, `strings`, and `inspect`
works, no job of any size blocks the loop for more than a frame, and no list, pattern, or
transaction grows without bound.

### P6. The inspector, checksums, strings, and changed bytes (M)

*Work:* `core/hex/inspect.rs`, 'hexinspector', and `:Hex inspect`; `core/hex/checksum.rs` and
`:Hex checksum`, with algorithms completed after it; `core/hex/strings.rs` and `:Hex strings`,
with the list limit; each in `SUBCOMMANDS` with its help tag; `Buffer::saved_text` and changed
bytes, the saved text getting the moved line break ([§5.3](#53-the-final-line-break)).

*Tests:* published test vectors for each checksum; inspector values in both byte orders, and near
the end of the file; the inspector on a character that is not a byte, on U+202E, and on a
combining mark; checksums refusing a character that is not a byte; the strings of a fixture, a
string longer than 200 bytes, and 100,000 strings; an unchanged file that ends in 0x0A showing no
changed byte after the move; snapshots of the inspector and of changed bytes; checksums of more
than 16 MiB in the worker.

*Done when:* the checksums match their test vectors, and the inspector and changed bytes show in
the snapshots.

### P7. Hex diff (M)

*Work:* runs of differing bytes in the diff worker; `:diffthis`, `:diffsplit`, and
`guru -d --hex`; the groups of [§4.12](#412-diff); `]c`, `[c`, `do`, and `dp`; collapsed rows;
the same number of columns in every window of the diff (D31), which scroll together by row;
characters that are not bytes; `:diffupdate`; refusing a diff of hex and text windows.

*Tests:* runs of equal files, files of different lengths, and a difference in the last byte; `do`
and `dp` at the end of the shorter file, and refusing a run that holds a character that is not a
byte; windows of different widths and 'hexcolumns' showing the same offsets in each row, also
after one of them is resized; snapshots; end to end with `guru -d --hex`.

*Done when:* two binaries can be compared and merged run by run.

### P8. Finishing (S)

*Work:* the README; AGENTS.md ([§10](#10-documentation)); a design note,
`designs/hex-edit-mode_<date>.md`, with the measurements; `runtime/doc/differences.md`; the
benchmarks of [§7](#7-responsiveness-and-performance) and the measurement of keystroke to frame;
a code review in `code_reviews/`; this plan moved to `plans/completed/`.

*Done when:* the six verification commands pass, the measurements meet NFR-1, and the documents
describe the feature as built.

---

## 9. Test Plan

| Level | What | Where |
|---|---|---|
| Unit | The layout (columns for a width, groups, byte order, short groups, addresses, hit tests); byte classes; numbers and addresses, with checked arithmetic at 2⁶⁴ − 1 and with 'hexoffset' near 2⁶³ − 1; byte lists; hex patterns and their compiled form, checked against a reference matcher on bytes, and their bounds (D7); bit operations; formats (round trips and known texts); checksums (published vectors: `crc32` of `123456789` is `cbf43926`, `adler32` of `Wikipedia` is `11e60398`); inspector values in both byte orders; strings and their limits; overwrites in `ChangeSet::map_position` and the undo tree; `UndoTree::is_ascii` | `src/core/hex/`, `src/core/text/change.rs`, `src/core/undo.rs` |
| xxd | Rows rendered as text against `xxd -c {n} -g {n}` with and without `-e`, `-u`, and `-o`, on fixtures and generated bytes. Without `xxd`, local runs skip with a `NOTICE:` line and CI (`CI` set) fails, as `tests/diff_vim.rs` does without `vim` | `tests/hex_xxd.rs` |
| Model | Random sequences of commands (motions, `r`, `R`, `x`, `p`, `P`, inserts, bit operations, undo, redo) run against a `Vec<u8>` with 'hexshift' on and off: after each step the bytes match, marks stay on their bytes while 'hexshift' is off, and undoing everything gives back the original | `src/core/editor/hex_tests.rs` |
| Editor | Every key and command of [§4](#4-user-experience) with counts, at the first and last byte and row, in empty and one-byte buffers, with each refusal and its message; `:Hex` on each kind of buffer; the final line break; the cursor's rule in hex windows and after leaving them; the refusals of D25; typing digits (D26) and `<C-a>` on groups (D27); registers and the clipboard, with 'clipboard' set (D13); each row of the table of characters that are not bytes ([§5.2](#52-byte-buffers)); marks, jumps, and other windows' cursors through overwrites; search offsets, `*`, `#`, `n`, `N`; Visual modes and blocks (D28); `.` and macros | `src/core/editor/hex_tests.rs` |
| Jobs | One hex job at a time; an edit job holding typed keys, and CTRL-C dropping them; jobs waited for in `:normal`, `:ldo`, macros, and mappings; a stale result dropped; unloading the buffer, closing the window, and quitting stopping a job; `:Hex grep` and `:Hex strings` stopping at 100,000 entries (D29) | `src/core/editor/hex_tests.rs`, `src/app/hex.rs` |
| Completion and help | `:Hex` completes its subcommands, panes, formats, algorithms, and file names, and each subcommand has a help tag (`every_guru_subcommand_has_a_help_tag`) | `src/core/editor/cmdcomplete.rs` |
| Rendering | Snapshots of the defaults; each 'hexgroup' and 'hexendian'; 'hexupper', 'hexoffset', and 'hextext'; narrow windows; the cursor and its mirror in each pane; the Visual modes; matches; changed bytes; the inspector; the status line; an empty buffer; a text window beside a hex window; hex diff | `src/ui/snapshots/` |
| Property | No frame of arbitrary bytes holds a control character | `tests/fuzz.rs` |
| Representation | The P1 tests: undo files of another reading refused, also when the texts are equal ASCII; the hash with the line break moved in before and after the history was made, and a move while an undo file is read; recovery of the form, with the file read again for another reading; binary buffers written with Unix line endings (D24); histories kept or started anew across a change of reading (D23); reloads after the move; format 1 data | `src/core/editor/undofile.rs`, `src/core/editor/recovery.rs`, `src/core/editor/files.rs`, `src/persist/` |
| Fuzz | `fuzz_hex_pattern`, `fuzz_hex_number`, `fuzz_hex_bytes`, `fuzz_hex_formats`, `fuzz_hex_command`; the targets for tampered undo files and hostile recovery data, extended with the new fields | `tests/fuzz.rs` |
| Release contracts | A case for each new `requires` | `tests/release_contracts.rs` |
| File scenarios | `:Hex` reading a file again through the real file service; `:Hex read`; `:Hex write` and `:{range}w` of a range and of a block write exactly its bytes and leave the buffer's modified state and saved text alone; a write in hex mode is byte-exact | `tests/file_changes.rs` |
| Remote | Editing in hex mode on this machine, an SSH host, and a container | `tests/remote_matrix.rs` |
| End to end | `guru --hex`: edit, write, and compare the bytes; `:Hex` on a text file and back; `guru -R --hex` refusing `:w`; SIGKILL while editing in hex mode, then recovery writing the exact bytes; `guru -d --hex` | `tests/pty.rs` |
| Themes | The script lists the new groups; every built-in theme styles them, HexPrintable aside, at every color depth; the committed Vim themes are what the script makes, so adding the groups changes none of them; every theme file is still built in | `src/core/theme/mod.rs`, `tests/vim_themes.rs`, `tests/themes.rs` |
| Benchmarks | `hex_draw`, `hex_motion`, `hex_search`; keystroke to frame in a hex window | `benches/baseline.rs`, `tests/pty.rs` |

There is no Vim differential test, because hex mode is guru's own; the editing cases in
`tests/editing/` keep checking that text windows behave as before.

---

## 10. Documentation

| Where | What | Phase |
|---|---|---|
| `runtime/doc/hex.md` (new) | Hex mode: entering it, the screen, the options, the keys, 'hexshift', typing digits, registers and the clipboard, search and hex patterns, `:Hex` and its subcommands, `go` and `:Hex goto`, numbers and byte lists, formats, checksums, strings, the inspector, diff, jobs and their limits, characters that are not bytes, and the final line break, with a `{#tag}` for each (`{#hex}`, `{#:Hex}`, `{#:Hex-xor}`, `{#'hexshift'}`, …) and one for each subcommand | P2 to P7 |
| `runtime/doc/options.md` | The ten options; 'binary' (binary buffers are written with Unix line endings, D24, and keep their form under a hex window, D25); 'clipboard' (not in hex windows, D13) | P1, P2, P3, P6 |
| `runtime/doc/syntax.md` | The nine groups | P2, P6 |
| `runtime/doc/map.md` | `<Leader>x`, `hex.toggle`, and `hex.pane` | P2 |
| `runtime/doc/starting.md` | `--hex` | P2 |
| `runtime/doc/undo.md`, `runtime/doc/recovery.md` | What undo files and recovery data record; when a history is kept across a change of reading (D23); recovery reading the file again when its data was made for another reading | P1 |
| `runtime/doc/diff.md` | Hex diff | P7 |
| `runtime/doc/differences.md` | Undo files checked against the reading and the text as well as the file, and histories across a change of reading (D23); hex mode is guru's own; its keys; `go` only in hex windows; 'clipboard' not in hex windows, and the clipboard registers taking only ASCII there (D13) | P1, P2, P3 |
| `README.md` | Hex editing among the features; the clipboard in hex windows among the differences from Vim | P8 |
| `AGENTS.md` | §2.3 and §2.4 (hex editing is built), §3 (`tests/hex_xxd.rs` in the `tests/` row), §4.1 (`xxd` in the image), §13 (the xxd test and the model test), §15 (CI installs `xxd`) | P2, P8 |
| `designs/hex-edit-mode_<date>.md` | The design as built, with the measurements | P8 |

---

## 11. Decisions

| # | Decision | Proposal | Why |
|---|---|---|---|
| D1 | What hex mode is | A way a window shows its buffer (the window option 'hex'), not a kind of buffer or a conversion | Text and hex windows can show one buffer; undo, registers, marks, recovery, remote files, and writing need no hex code |
| D2 | Which buffers | Byte buffers ('binary' and Latin-1) only. `:Hex` reads an unmodified file buffer again as bytes, refuses a modified one unless given `!`, and makes an empty buffer without a file a byte buffer | Exact offsets need one character per byte, and reading again is the only safe way to get the bytes of a text that was decoded otherwise |
| D3 | The final line break | Moved into the text when a hex window first shows a byte buffer, outside the undo tree, keeping the modified state, with 'endofline' turned off. The buffer records the move and keeps its line break in its text from then on: later reads of the file move theirs in too | One code path for every reader and edit; the undo tree stays consistent ([§5.3](#53-the-final-line-break)), also across reloads; the bytes do not change |
| D4 | Inserting and deleting | Only with 'hexshift', which is off by default. Overwriting, adding at the end, and removing from the end are always allowed, and a refused command changes nothing | Moving bytes breaks the offsets most binary formats depend on, and bvi's `memmove` is off by default too. bvi overwrites when it is off; guru refuses, so that `i` never overwrites |
| D5 | Keys | Vim's grammar with bytes for characters and rows for lines; `<Tab>` switches panes; `r`, `f`, `F`, `t`, and `T` read two hex digits in the hex pane; keys with no meaning for bytes are refused | Vim habits carry over. `<Tab>` is bvi's key, and the hex keymap layer lets a mapping replace it; where the terminal cannot tell `<C-i>` from `<Tab>`, `<C-i>` switches panes too |
| D6 | Search keys | `/` and `?` read the pane's kind of pattern; `:Hex find` searches hex from either pane | bvi's `\` is guru's `<Leader>`, and `#` is Vim's backward search for the word under the cursor |
| D7 | Hex patterns | Hex pairs with optional spaces, `??`, nibble wildcards, quoted text, and `{n}` or `{n,m}`, compiled to Perl and validated like every pattern; bytes match exactly. A pattern has at most 65,536 items and repetitions from 1 to 65,535 (`n` may be 0 when `m` is not, and `n` is at most `m`), has no empty quoted text, and must match at least one byte; `:Hex grep` and `:Hex replace` take matches that do not overlap | One regex engine and one dialect (AGENTS §10.1); a hex pattern is a notation for a Perl one. The bounds refuse, with a message that says why, what the regex engine's size limit would refuse without one, and since no match is empty, every scan moves on |
| D8 | Ex ranges | Rows, as lines are in text windows; a Visual range is the exact bytes selected; other commands that take lines are refused | Keeps Vim's grammar; bytes are exact through Visual mode and `:Hex goto` |
| D9 | `:Hex` subcommands | The names of [§4.8](#48-ex-commands); bvi's `sl`, `sr`, `rl`, and `rr` become `shl`, `shr`, `rol`, and `ror` | Design D28 (a capitalized command with subcommands); spelled out so that they read clearly |
| D10 | Command line | `--hex`, implying `-b`, without a short form | Vim's `-x` is encryption; a long form cannot clash |
| D11 | Row format | xxd's: `xxd -c 16 -g 1` by default | Familiar, checked against xxd, and `:Hex yank xxd` text reads back with `xxd -r` |
| D12 | Default mapping | `<Leader>x` for `hex.toggle` | Free, and beside the other `<Leader>` defaults |
| D13 | Registers and the clipboard | Bytes as Latin-1 characters, charwise; `p` refuses characters above U+00FF and names `:Hex put utf8`. 'clipboard' does not apply in hex windows, and there `+` and `*` take and give only ASCII text; `:Hex yank {format} +`, `:Hex put utf8 +`, and `:Hex put raw +` carry other bytes as text | No new kind of register, and text is never converted silently. The system clipboard holds UTF-8 text, which some programs cut at a NUL, so raw bytes cannot round-trip through it, and with `unnamedplus` every `y` would try. guru already keeps 'clipboard' from copying the text of files on the persistence skip list |
| D14 | Text pane | `ascii` by default, and `latin1` as the other value of 'hextext' | What xxd and bvi show; Latin-1 for Western text |
| D15 | Order | P1 before any hex code | Hex mode makes the hazards of [§3.2](#32-problems-found-while-planning) common |
| D16 | Thresholds | Jobs over more than 16 MiB run in the worker, and an edit may change at most 256 MiB; both are constants measured in P5 | A scan of 16 MiB takes about a frame; the limit bounds the memory of an undo step |
| D17 | Dependencies | None new: CRC-32, Adler-32, the sums, and base64 in guru's code, and BLAKE3 from the crate guru has | Small algorithms with published test vectors; a lean tree (AGENTS §12) |
| D18 | Remembering hex mode | Per buffer, for the session ([Q2](#12-open-questions-and-later-work) for later) | Switching buffers does not lose the view |
| D19 | Numbers | Decimal, `0x`, `0o`, `0b`, `_`, `k`, and `m`; `+`, `-`, and `$` in addresses | bvi's numbers without leading-zero octal, which surprises |
| D20 | Hex diff | Bytes compared at equal offsets; the windows of a diff all hex or all text | What patching and firmware work need; alignment later ([Q4](#12-open-questions-and-later-work)) |
| D21 | Old undo files | Undo files of format 1 are not loaded after P1; recovery data of format 1 still recovers | An old undo file cannot show which text it belongs to; recovery data is the user's data |
| D22 | Option names | A `hex` prefix, and short names of `hx` and a letter | Keeps them together in `:set all` and completion, with no clash with Vim's or guru's names |
| D23 | Undo history across a change of reading | Kept only when the texts are equal, the readings differ only in their encoding and 'binary', both encodings write ASCII as one byte each, and every text in the history is ASCII (`UndoTree::is_ascii`); otherwise it starts anew, and the message says so. It applies to `:Hex on`, `:e ++bin`, `:e ++nobin`, and `:e ++enc` | The text of every state of a kept history is then the same bytes in both readings, so undo never brings back text that the new reading writes as other bytes. Vim keeps a reload's history under 'undoreload' whatever the reading, so this is a documented difference |
| D24 | 'fileformat' in binary buffers | A binary buffer is written with Unix line endings whatever 'fileformat' says | What Vim does (`:help 'binary'`). Today `:set fileformat=dos` in a `-b` buffer writes CR LF for every LF ([§3.2](#32-problems-found-while-planning)) |
| D25 | The form of a hex window's buffer | While a hex window shows a buffer, `:set nobinary` for it and `:e ++nobin` or `++enc` in its windows are refused, naming `:Hex off`; `:set nobinary` is refused too in a buffer whose final line break is in its text, naming `:e ++nobin` | Offsets need one character per byte. The other options that decide a file's bytes do not apply while 'binary' is set (D24), so refusing these commands keeps the rule. Leaving hex mode in the windows instead would change views the user did not ask to change |
| D26 | Typing digits | The digit is the unit of typing in the hex pane: in Replace mode a digit replaces one nibble and keeps the other; Insert mode's first digit inserts a byte whose low nibble is 0; `<BS>` takes back one digit; `<Esc>` keeps the byte as it shows | A digit typed over a byte never loses the other nibble, so `<Esc>` after one digit loses nothing, and `<BS>` takes back exactly what was typed ([§4.5](#45-editing)) |
| D27 | `<C-a>` and `<C-x>` | On the group the window shows: the 'hexgroup' bytes from the cursor's offset rounded down to a multiple of 'hexgroup', in 'hexendian' order, wrapping around. A short last group, or the part of a group that a Visual selection covers, is a number of its own width | The number the user sees is the number that changes, and no number reaches past the end of the file or outside a selection |
| D28 | Blocks and ex commands | With a `<C-v>` block, the bit operations and `fill` work on each row's part of the block, a byte list starting again in each row; `yank`, `checksum`, and `write` take the block's bytes one row after another; the other subcommands refuse a block. A job's target is a range, or a block by its rows and columns | A block selects a column of fields in records, and a key must meet each field at the same place. A target of rows and columns stays small for a block of any size |
| D29 | Hex jobs | One at a time, a second refused with `HexError::Busy`. An edit job holds typed keys until it ends, and CTRL-C stops it and drops them; a job that only reads lets typing go on. `:normal`, `:ldo`, lines of commands, macros, and mappings wait for a job they start. Unloading the buffer or closing the window stops a job, and quitting stops it and waits for it. Lists stop at 100,000 entries (`HEX_LIST_LIMIT`) of at most 200 bytes | The conventions of `:grep` and `:make`. Keys typed during an edit job would change the buffer and so make the job's result stale. The limits bound memory for a file of any size |
| D30 | Appending | `:Hex write` has no `>>` until `:w >>` exists ([Q14](#12-open-questions-and-later-work)) | Appending needs a safe write of its own in every environment, because a temporary file and a rename replace a file rather than add to it; it belongs to `:w >>` first |
| D31 | Columns in hex diff | The windows of a hex diff use the same number of columns, the fewest that any of them would use alone | A row holds the same offsets in every window, so collapsed rows match and the windows scroll together by row |
| D32 | Language servers | None is started for a byte buffer (formerly [Q5](#12-open-questions-and-later-work)) | A language server can do nothing with a binary's text, and the review agrees |

**Approvals needed** (AGENTS §5.2):

- The public items of [§5.9](#59-public-items), including the changes to `Window`, `Buffer`,
  `Edit` and the undo tree (overwrites, `UndoTree::is_ascii`), `Effect`, `ServiceMessage`,
  `UndoSave`, `UndoLoad`, `SnapshotHeader`, `FoundRecovery`, the file service's read request,
  and `guru::Error` (`Error::Hex`).
- The formats of undo files and recovery data (P1), with D21.
- Adding the `xxd` package to CI and to the devcontainer image. It is a test program, not a
  crate.
- The behavior that differs from Vim's, which `runtime/doc/differences.md` will list: in hex
  windows, the keys and commands of [§4.4](#44-moving) to [§4.8](#48-ex-commands) and the
  clipboard rule of D13; in every window, undo files refused for another reading of the file
  and histories started anew across a change of reading (D23), where Vim keeps them under
  'undoreload', and `:set nobinary` refused while a hex window shows the buffer or after its line
  break moved (D25). D24 makes guru write binary buffers as Vim writes them.

No new dependency and no `unsafe` code are needed (D17).

---

## 12. Open Questions and Later Work

| # | Question | Recommendation |
|---|---|---|
| Q1 | Read part of a file (bvi's `-s`, `-e`, and `-n`), or files larger than `[files] max_file_size_mib`? | Later. It needs a buffer that holds part of a file, and a write that patches the rest |
| Q2 | Remember hex mode across sessions in the state file? | Later, with the state file's other data for each file |
| Q3 | More text panes: UTF-8, UTF-16, EBCDIC? | Later, as more values of 'hextext' |
| Q4 | A diff that aligns inserted and deleted bytes? | Later. Binaries need moved blocks, which a line diff's algorithm does not find |
| Q5 | Keep language servers away from byte buffers? | Now D32: yes, in P2, as the review also recommends |
| Q6 | Search for a typed value (`:Hex find u32 1234`)? | Later; it compiles to a hex pattern |
| Q7 | Vim's `go` and `:goto` in text windows? | Yes, as a change of its own: they are Vim commands guru lacks |
| Q8 | `{` and `}` over runs of equal bytes, as over paragraphs? | Later |
| Q9 | Addresses in decimal? | Later, as an option |
| Q10 | `:s` over the bytes of a Visual range? | Later; `:Hex replace` covers bytes |
| Q11 | `I` and `A` at the start and end of the row, as in Vim, or `A` at the end of the file, as in bvi? | The row, as in Vim; `G$a` adds bytes at the end of the file. The review agrees |
| Q12 | Timestamps, GUIDs, and other types in the inspector? | Later |
| Q13 | SHA-256, SHA-1, and MD5 checksums? | Only if a dependency is approved; `sha2` is already in `Cargo.lock` through another crate |
| Q14 | Appending with `:w >>` and `:Hex write >>`? | Later, as a change of its own: it needs an append in the file service and in each environment, which a temporary file and a rename cannot give, and conformance tests for it (D30) |
| Q15 | A register that remembers that it holds bytes, so that a yank into `+` could carry them as base64 and a put could read them back? | Later, if users ask: D13's refusals and the formats of `:Hex yank` and `:Hex put` cover these cases without a new kind of register |
| Q16 | Load an undo file made for another reading of the file under the rule of D23, as a history in memory is kept? And keep a history whatever it holds when the two readings share their encoding, so that only 'binary' changes? | Later. Both are safe, because the text of every state is then the same bytes in both readings, but P1 refuses such undo files and D23 starts such histories anew, which loses history and never text |

---

## 13. Requirements Traceability

| Requirement | Where it is met |
|---|---|
| R1 | [§4](#4-user-experience); P2 to P5; [Appendix A](#appendix-a-bvi-and-guru) |
| R2 | [§4.10](#410-formats) to [§4.12](#412-diff); P5 to P7 |
| R3 | [§5.3](#53-the-final-line-break), [§5.5](#55-keys-and-edits) (overwrites, digits, D26); the exact writes of [§4.8](#48-ex-commands); P1; the model test and the end-to-end test of P3 |
| R4 | [§5.1](#51-overview), [§5.8](#58-drawing) |
| R5 | [§5.7](#57-background-jobs) (D29), [§7](#7-responsiveness-and-performance); P5 |
| R6 | [§4.7](#47-searching), [§5.6](#56-search) (the bounds of D7); P4 |
| R7 | [§5.10](#510-contracts), [§5.11](#511-errors) |
| R8 | The fuzz targets of [§9](#9-test-plan) |
| R9 | [§4.4](#44-moving) to [§4.8](#48-ex-commands); D5; `runtime/doc/differences.md` |
| R10 | [§4.2](#42-the-screen) (`g8`), [§4.11](#411-checksums-strings-and-the-inspector) (the inspector), [§5.8](#58-drawing), [§6](#6-security); the printable-frame property |
| R11 | [§3.2](#32-problems-found-while-planning), [§5.2](#52-byte-buffers), [§5.3](#53-the-final-line-break); D23 to D25; P1 |
| R12 | [§6](#6-security); `tests/remote_matrix.rs` |
| R13 | [§7](#7-responsiveness-and-performance); the benchmarks and measurement of P8 |
| R14 | [§10](#10-documentation) |

---

## 14. Risks

| Risk | Mitigation |
|---|---|
| Hex keys surprise Vim users: `<Tab>`, `r` reading two digits, refused keys | Each refusal says why; the keys follow Vim's grammar; `<Tab>` is in a keymap layer that a mapping overrides; the help page lists every key |
| 'hexshift' off refuses `x`, `i`, and inserting puts | The message names the option, and `R` and `r` overwrite; it is bvi's default, and one `:set` away |
| Moving the final line break into the text surprises someone with a text window on the same buffer | It happens only to byte buffers that a hex window shows, the bytes do not change, and the help explains it |
| Undo files of format 1 are not loaded after P1 | The release notes say so; only persistent undo history is lost, never text, and recovery data of format 1 still recovers |
| Bytes from 0x80 to 0xFF take two bytes each in the rope | As with `-b` today; the file size limit and the 256 MiB edit limit bound it |
| xxd's output differs between versions | The test uses only the options whose output was checked (`-c`, `-g`, `-e`, `-u`, `-o`), and its notice names the xxd version when the comparison fails |
| Drawing a hex window in a large file is slow | Only the visible rows are read; P8's benchmarks check NFR-1 |
| bvi's license | bvi is under the GPL (GPLv2 according to SourceForge, GPL-3.0-only according to FreshPorts). guru takes no code or text from it, only behavior its manual page describes |
| Text put into a hex window as Latin-1 when UTF-8 was meant | `p` refuses characters above U+00FF and names `:Hex put utf8` |
| Users of `clipboard=unnamedplus` expect `y` in a hex window to reach the clipboard | The help and `runtime/doc/differences.md` explain why it does not; `"+y` of ASCII works, and a refusal names `:Hex yank {format} +` |
| Undo history is lost when `:Hex` or `:e ++bin` changes the reading of a file whose history holds non-ASCII text | The message says that the history starts anew; no text is lost, and Q16 can relax the rule later |
| An edit job over a large file holds typed keys | Only edits over 16 MiB run as jobs, the status line shows the job, and CTRL-C stops it and drops the keys |
| `:set nobinary` is refused after the final line break moved, where Vim would allow it | The message names `:e ++nobin`, which reads the file as text again |

---

## 15. Revision History

| Date | Change |
|---|---|
| 2027-01-01 | First draft |
| 2027-01-01 | Revised after the plan review; [Responses to the Review](#responses-to-the-review) lists the changes |

---

## Appendix A. bvi and guru

What each bvi 1.5.0 feature becomes in guru. bvi's behavior comes from its manual page; a
command the page does not list is not in the table.

| bvi 1.5.0 | guru | Notes |
|---|---|---|
| `bvi file`; `bview` and `bvi -R` | `guru --hex file`; `guru -R --hex file` | |
| `-c cmd` | `guru --hex +{command} file` | |
| `-f script` | — | guru has no `:source` (design Q11) |
| `-s`, `-e`, `-n` | — | [Q1](#12-open-questions-and-later-work) |
| bmore | — | Not in scope |
| The address, hex, and ASCII sections, 16 bytes a row on 80 columns | xxd's rows, 16 bytes by default ('hexcolumns') | |
| `h`, `j`, `k`, `l`, the arrows, `^H`, space, `+`, `-`, CR | The same keys, by bytes and rows | |
| `^`, `$`, `n\|` | The same, in the row | |
| `H`, `M`, `L`; `^F`, `^B`, `^D`, `^U`, `^E`, `^Y`, `^L`; `z` CR, `z-`, `z.` | The same, with `zt`, `zz`, and `zb` | |
| `nG` (byte n), `G` (the end of the file) | `{n}go` (byte n, counted from 1) or `:Hex goto n`; `G` (the last row) | `{n}G` is row n, as it is line n in Vim |
| `f`, `F` | `f`, `F`, `t`, `T`, `;`, `,` in the row | Two hex digits in the hex pane |
| `w`, `b`, `e`; `W`, `B` | `w`, `b`, `e`, `ge`; `W`, `B`, `E`, `gE` | 'hexwordlength' is bvi's `wordlength` |
| TAB | `<Tab>` | |
| `/`, `?` (text); `\`, `#` (hex); `n`, `N` | `/` and `?` in the text pane (Perl) and in the hex pane (hex); `:Hex find`; `n`, `N` | D6 |
| `.`, `[]`, `*` with `magic`; `\n`, `\r`, `\t`, `\0` | Perl patterns in the text pane: `.`, `[...]`, `*`, `\n`, `\r`, `\t`, `\x{00}` | AGENTS §10.1 |
| `m{a-z}`; `'x` and `` `x `` (the mark in the ASCII or the hex section); `''` and ``` `` ``` | `m{a-zA-Z}`; `'x` (the row), `` `x `` (the byte); `''` and ``` `` ``` | As in Vim |
| `i`, `I` | `i`, `a`, `I` | bvi overwrites when `memmove` is off; guru refuses (D4) |
| `A` (append at the end of the file) | `A` after the row ([Q11](#12-open-questions-and-later-work)); `G$a` at the end of the file | |
| `r`, `R` | `r`, `R` | |
| `p` (insert the yank buffer) | `p`, `P`, `gp`, `gP` | They overwrite when 'hexshift' is off |
| `o` (replace with the yank buffer) | `P` with 'hexshift' off; Visual `p` | `o` opens a line in Vim, so hex windows refuse it |
| `P` (put at the end of the file) | `G$p` | |
| `y` with a count or a motion | `y{motion}`, `yy`, `Y`, Visual `y`, `:Hex yank` | |
| `u` (undo, and undo the undo) | `u`, `<C-r>`, and the undo tree | |
| `ZZ`; `^G` | `ZZ`; `<C-g>` | |
| `:w`, `:w!`, `:w file`, `:q`, `:q!`, `:e`, `:e!`, `:e #`, `:n`, `:f`, `:sh`, `:!cmd`, `:version` | The same commands | |
| Ranges of byte offsets (`:5,10w foo`, `:^,'aw foo`) | Ranges of rows, or the bytes of a Visual range (`:'<,'>w foo`, `:'<,'>Hex write foo`) | D8 |
| `:i` (ASCII), `:a` and `:c` (hex) | `:Hex insert`, `:Hex append`, `:Hex change`, and `:Hex set` | Byte lists take hex pairs and quoted text |
| `:and`, `:or`, `:xor`, `:neg`, `:not` | `:Hex and`, `or`, `xor`, `neg`, `not` | A byte list of several bytes is a repeating key |
| `:sl`, `:sr`, `:rl`, `:rr` | `:Hex shl`, `shr`, `rol`, `ror` | D9 |
| `memmove` | 'hexshift' | Off by default in both |
| `columns` | 'hexcolumns' | |
| `offset` | 'hexoffset' | |
| `wordlength` | 'hexwordlength' | |
| `reverse` (printable characters with the high bit set in reverse video) | 'hextext' set to `latin1`, and the HexHigh group | |
| `ignorecase`, `readonly`, `scroll`, `showmode`, `wrapscan` | 'ignorecase', 'readonly', 'scroll', 'showmode', 'wrapscan' | 'ignorecase' applies to patterns typed in the text pane |
| `magic`, `terse`, `unixstyle`, `window`, `autowrite` | — | Patterns are Perl's; guru has no 'autowrite' |


---

## Plan Review (2027-01-01)

### Executive Summary

This is a thorough, pragmatic plan that fits `guru`'s architecture well. Choosing hex mode as a
window view over existing Latin-1 byte buffers (D1/D2), moving the final `0x0A` into the buffer
text instead of maintaining a virtual byte (D3), keeping `'hexshift'` off by default while
refusing rather than silently overwriting on `i`/`x` (D4), reusing the existing transaction,
undo, search, and environment layers without adding new crate dependencies (D7/D17), and
front-loading P1 representation safety (D15) are all strong design decisions.

Cross-checking the plan against the current codebase (`src/core/editor/mod.rs`,
`src/core/text/rope.rs`, `src/core/editor/files.rs`, `src/core/editor/filecmd.rs`,
`src/files/write.rs`, `src/core/editor/recovery.rs`, `src/core/editor/undofile.rs`,
`src/core/options/mod.rs`, `src/clipboard/mod.rs`, and `src/core/search/`) and hex-editor
conventions identified **0 Critical**, **4 High**, **5 Medium**, and **2 Low** issues to
address before P1 begins:

| # | Severity | Finding |
|---|---|---|
| [H-1](#h-1-unbounded-hex-grep--hex-strings-results-and-hex-pattern-compilation-blowup) | High | Unbounded `:Hex grep` / `:Hex strings` result lists and uncapped hex-pattern repetitions (`??{1000000}`, `?f{50000}`, zero-width `{0}`/`""`) create memory/CPU DoS vectors |
| [H-2](#h-2-hex-write---and-rangew-rely-on-unimplemented-append-and-byte-range-write-paths) | High | `:[range]Hex write [>>] {file}` and `:{range}w {file}` assume `>>` append and byte-range writes that do not exist in `WriteRequest` / `files/write.rs` / `Env` |
| [H-3](#h-3-editorcursor_is_valid-contract-break-mutable-byte-buffer-invariants-and-non-latin-1-characters) | High | Normal-mode cursor on `0x0A` violates `Editor::cursor_is_valid()`; `:set nobinary`/`fenc`/`ff`/`bomb` can invalidate `is_byte_buffer()` under an open hex window; non-Latin-1 (`> U+00FF`) characters lack behavior in hex ops/inspector/checksums/diff |
| [H-4](#h-4-system-clipboard-round-tripping-of-raw-binary-bytes-d13-truncates-nul-and-corrupts-high-bytes) | High | System clipboard round-tripping of raw binary bytes (D13) truncates/rejects `0x00` (NUL) and mojibakes `0x80..0xFF` via UTF-8, risking silent data corruption under `clipboard=unnamedplus` |
| [M-1](#m-1-p1-representation-safety-recovery-re-read-cross-encoding-undo-files-and-saved_text-newline-sync) | Medium | P1 recovery runs after `file_loaded` decoded the file (needs re-read when form differs); format-2 undo files need `(encoding, binary)` alongside text hash and must tolerate `move_final_newline` revision bumps; `saved_text` must stay aligned with moved `\n` |
| [M-2](#m-2-hex-editor-editing-conventions-nibble-semantics-group-alignment-and-multi-window-sync) | Medium | Unspecified nibble behavior in `R` (`0xa5` vs `0xa0`, `<BS>` by nibble vs byte), `<C-a>`/`<C-x>` alignment and EOF/Visual boundaries, and sibling-window `HexView` synchronization on edits |
| [M-3](#m-3-visual-block-c-v-multi-range-commands-and-hex-diff-column-alignment) | Medium | `<C-v>` block selections produce disjoint per-row byte ranges incompatible with single-range `AddressContext`/`HexJob`; hex diff row scrolling breaks if windows have different effective `'hexcolumns'` |
| [M-4](#m-4-terminal-sanitization-details-and-hexoffset-arithmetic-bounds) | Medium | Confirm `is_unprintable` (bidi controls, format chars, standalone combining marks) in `g8`/inspector, and guard `'hexoffset'` arithmetic against overflow/underflow |
| [M-5](#m-5-option-validation-rule-hex-completion-and-background-job-lifecycle) | Medium | Validate `'hexgroup'` via `Rule::OneOfNumbers` in `core/options/mod.rs` (covering `config.toml` too); specify `:Hex` `SUBCOMMANDS`/argument completion, `:global`/`:normal` behavior, and `HexJob` concurrency/cleanup |
| [L-1](#l-1-error-type-wiring-and-0-based-vs-1-based-offset-clarity) | Low | Wire `HexError` into `tests/error_types.rs`, generalize `NotLatin1` for buffer bytes (not only registers), and clarify 1-based `go` vs 0-based `:Hex goto` |
| [L-2](#l-2-testing-and-snapshot-consistency-details) | Low | Match `tests/diff_vim.rs` CI-fail/local-skip pattern in `tests/hex_xxd.rs` and confirm `generate.vim` updates keep `tests/themes.rs` green |

---

### Detailed Findings

#### H-1: Unbounded `:Hex grep` / `:Hex strings` results and hex-pattern compilation blowup

- **Plan sections:** §4.7, §4.11, §5.6, §5.7, §6
- **Security & Robustness Issues:**
  1. **Unbounded location-list memory DoS:** `:Hex grep ??` on a 100 MiB file matches
     100,000,000 times, and `:Hex strings 1` produces tens of millions of entries. §5.7 caps
     *edits* at 256 MiB, but neither `:Hex grep` nor `:Hex strings` caps the number of results
     collected in the worker or pushed into the location list — a single command can OOM the
     editor.
  2. **Hex-pattern expansion / compiler blowup:** In §5.6, `?f` expands to a 16-entry character
     class (~98 bytes) and `{n}` / `{n,m}` compiles directly to regex repetition. Unbounded
     inputs such as `??{10000000}` or `?f{50000}` can blow up compiled-regex size or memory
     before `BACKTRACK_LIMIT` ever runs.
  3. **Zero-width matches:** Patterns like `""` (empty quoted text) or `00{0}` produce
     zero-width matches, which can loop infinitely or behave surprisingly in `:Hex grep` and
     `:Hex replace` unless rejected or explicitly advanced by 1 byte.
- **Recommendation:**
  - Cap `:Hex grep` and `:Hex strings` results at a constant limit (e.g., `MAX_HEX_RESULTS =
    10_000`, consistent with quickfix/completion caps) and report truncation clearly in the
    message area.
  - Bound hex-pattern source length, compiled Perl pattern byte length, and repetition counts
    `{n,m}` (e.g., `m <= 65_535`, `n <= m`, rejecting `m == 0` and empty patterns `""` with
    `HexError::Pattern`).

#### H-2: `:[range]Hex write [>>] {file}` and `:{range}w {file}` rely on unimplemented append and byte-range write paths

- **Plan sections:** §4.8, §5.9, §6, §8 P3 & P5
- **Codebase Findings:**
  1. **No `>>` append infrastructure exists:** [filecmd.rs](file:///workspaces/guru/src/core/editor/filecmd.rs#L62-L63)
     explicitly rejects `:w >>` (`"guru: appending with :w >> is not supported yet"`), and
     neither `WriteRequest` ([event.rs](file:///workspaces/guru/src/core/event.rs#L151)),
     [write.rs](file:///workspaces/guru/src/files/write.rs), nor `Env` implements an append
     operation. Supporting `:Hex write >>` requires either extending `WriteRequest` / `Env`
     (with a clear safe-append design across local, SSH, and container environments — noting
     that atomic temp-file+rename does not apply directly to append) or deferring `>>` alongside
     `:w >>`.
  2. **Byte-range writes vs line-range writes:** `Editor::write_buffer`
     ([files.rs](file:///workspaces/guru/src/core/editor/files.rs#L549-L561)) slices by
     `lines: Option<(LineIdx, LineIdx)>` and joins lines with `'\n'`. Writing an arbitrary
     Visual byte slice (`:'<,'>w {file}` or `:[range]Hex write {file}`) needs a byte-slice
     `WriteSpec` path that extracts exact `Range<FileOffset>` bytes and forces
     `SaveFormat { encoding: Latin1, bom: false, final_newline: false, .. }` so no trailing
     `0x0A` is added or lost.
  3. **Partial-write state & skip-list semantics:** Specify that `:Hex write {file}` and
     partial `:{range}w {file}` never clear the buffer's modified flag, never overwrite
     `Buffer::saved_text()`, and preserve skip-list protection when writing to another path.
- **Recommendation:** Either add append (`Overwrite::Append` / `Env::append`) and byte-slice
  `WriteSpec` explicitly to §5 and §5.9 (with remote conformance tests), or drop `[>>]` from
  P5 and track it alongside `:w >>`.

#### H-3: `Editor::cursor_is_valid()` contract break, mutable byte-buffer invariants, and non-Latin-1 characters

- **Plan sections:** §4.1, §4.2, §4.5, §5.2, §5.4, §5.10
- **Codebase Findings:**
  1. **`Editor::cursor_is_valid()` will panic in debug/test builds:**
     [mod.rs](file:///workspaces/guru/src/core/editor/mod.rs#L1007-L1025) checks
     `len == 0 || (col < len && is_grapheme_boundary(line, col))` in Normal mode, where
     `line.len_bytes()` excludes `'\n'` ([rope.rs](file:///workspaces/guru/src/core/text/rope.rs#L394-L416)).
     §5.4 places `window.cursor()` directly on `0x0A` bytes (`col == len`) in Normal mode,
     which immediately violates `#[ensures(self.cursor_is_valid())]` on `Editor::handle`,
     `Editor::open`, and `Editor::run_startup_commands`.
     - **Fix:** Update `cursor_is_valid()` to allow `col <= len` on lines ending in `'\n'` (and
       verify `HexView::cursor` bounds) when `self.window.hex.is_some()`, and clamp the text
       cursor back off `'\n'` whenever leaving hex mode (`:Hex off`, `:set nohex`).
  2. **Invalidating `is_byte_buffer()` while a hex window is open:** Nothing in §4.3 or §5.2
     prevents the user from running `:set nobinary`, `:set fileencoding=utf-8`, `:set
     fileformat=dos`, or `:set bomb` while a hex window (or a sibling text window on the same
     buffer) is active ([setcmd.rs](file:///workspaces/guru/src/core/editor/setcmd.rs#L225)).
     Leaving `window.hex = Some(...)` on a buffer whose `is_byte_buffer()` became `false` breaks
     hex mode's core invariant.
     - **Fix:** Refuse `:set nobinary` / `:set fileencoding=...` (other than `latin1`) /
       `:set fileformat=...` / `:set bomb` while any window shows the buffer in hex mode, or
       automatically leave hex mode on those windows with a clear message.
  3. **Undefined behavior on `> U+00FF` characters in hex operations:** §4.2 and §5.2 handle
     characters above `U+00FF` (typed in a sibling text window) by displaying `??` and refusing
     writes, but do not specify what `ga`, `g8`, the inspector, `:Hex checksum`, `:Hex xor` /
     bit ops, `<C-a>`/`<C-x>`, `:Hex yank {format}`, and hex diff do when their byte range
     contains a non-Latin-1 character.
     - **Fix:** Explicitly specify: ops, checksums, formats, and `<C-a>`/`<C-x>` return
       `HexError::NotLatin1 { offset }` (never truncating `ch as u8` or panicking); `ga`, `g8`,
       and the inspector report the invalid non-byte code point cleanly; hex diff treats any
       non-byte `char` as distinct from every valid `u8` (and refuses `do`/`dp` copying it).

#### H-4: System clipboard round-tripping of raw binary bytes (D13) truncates NUL and corrupts high bytes

- **Plan sections:** §3.1, §4.5, §11 D13
- **Issue:** §4.5 and D13 state that raw Latin-1 bytes in registers *"pass through the system
  clipboard as text."* On Linux, `arboard` ([clipboard/mod.rs](file:///workspaces/guru/src/clipboard/mod.rs#L112-L120))
  and X11/Wayland `UTF8_STRING` selections (as well as terminal emulators handling OSC 52)
  treat clipboard payloads as UTF-8 text and routinely **truncate or reject NUL (`0x00`) bytes**.
  In addition, Latin-1 bytes `0x80..0xFF` are UTF-8 encoded in Rust `String`s as two-byte
  sequences (`U+0080..U+00FF`), producing mojibake in external applications. Worse, if a user
  has `set clipboard=unnamedplus` (a very common Vim setting), every plain `y` in hex mode
  writes raw binary bytes to the system clipboard, and a subsequent `p` reading back from the
  system clipboard can silently paste truncated bytes!
- **Recommendation:** Keep internal registers (`""`, `"0`–`"9`, `"a`–`"z`) as exact Latin-1
  byte strings, but **do not** push raw binary bytes containing NUL or non-ASCII bytes to the
  system clipboard on plain `y` (or warn / require an explicit text format such as `:Hex yank
  hex`, `spaced`, `base64`, `c`, `xxd`, or `utf8` for `"+`/`"*` and `clipboard=unnamed*`).

#### M-1: P1 representation safety — recovery re-read, cross-encoding undo files, and `saved_text` newline sync

- **Plan sections:** §3.2, §5.3, §5.8, §8 P1
- **Issues (verified against [recovery.rs](file:///workspaces/guru/src/core/editor/recovery.rs#L210-L315)
  and [undofile.rs](file:///workspaces/guru/src/core/editor/undofile.rs#L40-L115)):**
  1. **Recovery runs *after* `file_loaded`:** Today, `find_recovery` fires only after the file
     has already been decoded into the buffer. If a user opens a recovered binary file (without
     a NUL in the first 8 KiB) via `guru file.bin` instead of `guru --hex file.bin`, the buffer
     is already decoded as UTF-8 when `recovery_found` discovers `binary = true, encoding =
     Latin1` in `SnapshotHeader`. To make *"undoing the recovery gives back the file's bytes"*
     hold, P1 must trigger a binary/encoding re-read of the base file before applying recovered
     text whenever the snapshot's `(encoding, binary)` differs from how the buffer was loaded —
     and specify what `"Show differences"` (`s`) does when the open buffer and recovery data
     have different forms.
  2. **Undo-file hash on pure-ASCII saved files:** A file that currently contains only ASCII
     LF text produces the **same** text hash when opened as UTF-8 vs Latin-1+binary. An undo
     tree recorded under UTF-8 can contain earlier states with characters above `U+00FF` (e.g.,
     `€`), or one recorded under Latin-1 can contain `0xFF` (`ÿ`) which writes different bytes
     under UTF-8. Include `(encoding, binary, line_ending, bom)` alongside the text hash in
     format-2 undo files (matching only compatible forms, or validating that every edit in a
     restored tree fits the target buffer's form).
  3. **Revision race with `move_final_newline`:** In [undofile.rs](file:///workspaces/guru/src/core/editor/undofile.rs#L95),
     `undo_read` checks `buf.revision() == revision`. If `:Hex` / `--hex` moves `\n` into the
     text while `Effect::LoadUndo` is in flight (or if `move_final_newline` increments
     `revision`), `undo_read` will silently drop the restored undo tree. Move the final `\n`
     before `load_undo_file` when opening directly in hex mode, and ensure `undo_read` handles
     both pre-move and post-move states cleanly.
  4. **`Buffer::saved_text` vs moving `\n` into the text (P6):** When `:Hex on` moves the final
     `0x0A` into `buf.text()` (§5.3), `Buffer::saved_text()` (cloned when the file was read
     with `endofline` on) lacks that trailing `'\n'`. Unless `saved_text` is also updated with
     that `'\n'`, the last byte of every unmodified binary file ending in `0x0A` will falsely
     highlight as `HexChanged`.

#### M-2: Hex editor editing conventions — nibble semantics, group alignment, and multi-window sync

- **Plan sections:** §4.4, §4.5, §5.4, §5.5
- **Issues:**
  1. **Mid-byte nibble behavior in `R` (Replace) and `i` (Insert):**
     - §4.5 defines the half-typed byte in `i`/`a` (`high << 4`), but does not state whether `R`
       preserves the existing byte's low nibble (e.g., typing `a` over `0x45` yields `0xa5` until
       the second digit, as HxD/ImHex do) or zeroes it (`0xa0`). Preserving the low nibble in
       `R` is the standard hex-editor convention and avoids surprising data loss if the user
       presses `<Esc>` after one digit.
     - Clarify whether `<BS>` in `R` steps back by **one nibble** (restoring the original byte
       when at `Nibble::Low`, and stepping to the previous byte when at `Nibble::High`) or
       always by a whole byte, and specify that `<Left>`, `<Right>`, `<Esc>`, and mouse clicks
       reset `nibble = Nibble::High`.
  2. **`<C-a>` / `<C-x>` group alignment and boundaries:** Clarify whether `<C-a>`/`<C-x>`
     operates on the **aligned** `'hexgroup'`-byte group containing the cursor (e.g., bytes
     `0x10..0x14` when cursor is at `0x12` with `hexgroup = 4`) or on the `'hexgroup'` bytes
     starting at the cursor (`0x12..0x16`), how a short trailing group at EOF is handled
     (refused vs narrow-width arithmetic), and how partial groups at Visual selection edges
     behave.
  3. **Multi-window `HexView` synchronization:** When two windows share a buffer (two hex
     windows, or a text window beside a hex window), edits in window A (or a completed
     `HexJobDone`, `:Hex read`, or undo/redo) can shrink the buffer below window B's
     `HexView.cursor` or `top_row`, or leave window B at `Nibble::Low`. Clamp/reconcile every
     window's `HexView` (and reset `nibble = High`) after any transaction on its buffer.

#### M-3: Visual block `<C-v>` multi-range commands and hex diff column alignment

- **Plan sections:** §4.5, §4.8, §4.12, §5.1, §5.7, §8 P5 & P7
- **Issues:**
  1. **Disjoint `<C-v>` ranges:** §4.5 permits length-preserving `:` commands (such as
     `:Hex xor`, `:Hex fill`, `:Hex not`, `:Hex shl`, `:Hex checksum`) on a `<C-v>` Visual
     block selection. Unlike `v`/`V`, a `<C-v>` block consists of **multiple disjoint per-row
     `Range<FileOffset>` slices**, whereas §5.1 and §5.7 model ranges as a single contiguous
     range. Either represent `:Hex` command/job targets as a `Vec<Range<FileOffset>>` (applying
     repeating keys continuously across the block's bytes, or row-by-row — document which!) or
     explicitly specify the exact subset of `:Hex` commands supported on `<C-v>`.
  2. **Hex diff column mismatch across splits (P7):** §4.12 collapses equal rows and scrolls
     hex-diff windows together by row. If the two windows have different effective
     `'hexcolumns'` (due to unequal split widths or `:setlocal hexcolumns=8`), row `r`
     corresponds to different byte offsets in each window, breaking alignment and collapsed-row
     correspondence. Synchronize effective columns across a hex-diff group (e.g., using the
     minimum width/columns of the diffed windows) or align scrolling by `FileOffset`.

#### M-4: Terminal sanitization details and `'hexoffset'` arithmetic bounds

- **Plan sections:** §4.2, §4.3, §4.9, §4.11, §6
- **Issues:**
  1. **Inspector and `g8` character safety:** §4.2 (`'hextext' = latin1`) thoughtfully excludes
     C1 controls `0x80..0x9F`, NBSP `0xA0`, and soft hyphen `0xAD`. For `g8` and the inspector
     UTF-8 preview (§4.11, §6), ensure rendering uses `core::text::is_unprintable` (and
     excludes standalone combining marks that would attach to the preceding space/delimiter) so
     bidirectional overrides (`U+202E`), zero-width format characters, and combining marks never
     corrupt the inspector line or command line.
  2. **`'hexoffset'` overflow/underflow:** `'hexoffset'` is a non-negative option added to
     displayed addresses and subtracted in `:Hex goto {address}`. Use checked/saturating `u64`
     arithmetic everywhere (`address.checked_sub(offset)`, `offset.checked_add(len)`), returning
     `HexError::Address` when `address < hexoffset` or `address >= hexoffset + len` rather than
     wrapping.

#### M-5: Option validation `Rule`, `:Hex` completion, and background job lifecycle

- **Plan sections:** §4.3, §4.8, §5.7, §8 P2 & P5
- **Issues:**
  1. **`'hexgroup'` validation in `config.toml`:** §8 P2 notes *"The table's rules have ranges
     but not sets, so 'hexgroup''s values are checked when it is set."* In
     [options/mod.rs](file:///workspaces/guru/src/core/options/mod.rs#L140-L157), `Rule` is a
     private enum; adding `Rule::OneOfNumbers(&'static [i64])` is trivial and guarantees
     `[editor] hexgroup = 3` in `config.toml`, `:set hxg=3`, and `:setlocal hxg=3` share one
     validation path.
  2. **`:Hex` completion & help-tag test:** Register `"Hex"` in `SUBCOMMANDS` in
     [cmdcomplete.rs](file:///workspaces/guru/src/core/editor/cmdcomplete.rs#L212) (every entry
     requires a `{#:Hex-<subcommand>}` tag for `every_guru_subcommand_has_a_help_tag`) and
     specify argument completion for formats (`yank`/`put`), algorithms (`checksum`), panes
     (`pane`), and file paths (`read`/`write`).
  3. **`HexJob` lifecycle and concurrency:** Specify whether at most one `HexJob` runs at a
     time (or one per buffer), whether a new `:Hex` job refuses or cancels a running one, that
     closing/deleting a buffer cancels its job, that `stop_all()` cancels and joins worker
     tasks on exit, and how `:Hex` behaves inside `:global`/`:normal` (blocking/waiting like
     `:grep`/`:make` or refused).

#### L-1: Error-type wiring and 0-based vs 1-based offset clarity

- **Plan sections:** §4.4, §4.9, §5.11
- **Notes:**
  - Confirm `HexError` is wired into `guru::Error` in `src/error.rs` (or listed in `NESTED` in
    [tests/error_types.rs](file:///workspaces/guru/tests/error_types.rs)) so
    `every_error_type_converts_into_the_crate_error` passes.
  - Generalize `HexError::NotLatin1` (or add a dedicated variant) so it covers non-Latin-1
    characters found in a shared buffer as well as in a register.
  - Note clearly in `runtime/doc/hex.md` and error messages that `{count}go` is 1-based file
    byte count (Vim convention, ignoring `'hexoffset'`) while `:Hex goto` is 0-based displayed
    address (including `'hexoffset'`).

#### L-2: Testing and snapshot consistency details

- **Plan sections:** §8 P2, §9
- **Notes:**
  - Match [tests/diff_vim.rs](file:///workspaces/guru/tests/diff_vim.rs)'s exact `CI` check in
    `tests/hex_xxd.rs` (fail when `CI` is set and `xxd` is missing; skip with a `NOTICE:`
    message locally).
  - When P2 adds the 9 `Hex*` variants to `Group` and `runtime/themes/vim/generate.vim`, verify
    `the_vim_theme_script_lists_every_group`, `every_built_in_theme_parses_at_every_depth_and_styles_every_group`,
    and `tests/themes.rs` all pass (and verify `HexNull`/`HexSpace`/`HexControl`/`HexHigh`/
    `HexChanged` are non-plain on every built-in theme, including `vim` and `ansi`).

---

### Review of Proposed Decisions (§11)

- **D1–D3, D4–D12, D14–D22:** Well-reasoned and aligned with `guru`'s architecture and
  conventions. Recommend accepting as proposed, incorporating the refinements in **H-1**
  (pattern/result caps), **H-2** (`>>` and byte-range writes), **H-3** (`cursor_is_valid`,
  buffer-form locking, non-Latin-1 ops), and **M-1** (P1 recovery re-read, undo-file form
  check, `saved_text` newline sync).
- **D13 (Registers & clipboard):** Revise per **H-4** so raw binary yanks never silently lose
  NUL bytes or mojibake high bytes through the system clipboard under `clipboard=unnamedplus`.
- **Q5 (Language servers on byte buffers):** Strongly recommend **Yes** in P2 — sending Latin-1
  decoded binary bytes to an LSP server wastes resources and can trigger server crashes or
  nonsensical diagnostics.
- **Q11 (`I` / `A` at row boundaries):** Agree with the recommendation (row boundaries match
  Vim's line-based `I`/`A` grammar consistently with `0`/`$`).

---

### Responses to the Review

Each finding was checked against the code before the plan was changed. Most hold as the review
states them. Where the code differs from a finding, the response says so, and the list after the
table gathers those corrections. Answering the review also turned up problems that it did not
name; the second list gives them.

| Finding | Response | Where the plan answers it |
|---|---|---|
| H-1 | Agreed. `:Hex grep` and `:Hex strings` stop at 100,000 entries of at most 200 bytes each, and say so (`HEX_LIST_LIMIT`). That is more than the review's 10,000, because a binary of a few megabytes often holds more strings than that, and the list stays bounded (about 20 MB of text). Hex patterns have at most 65,536 items, repetitions from 1 to 65,535 (`n` may be 0 when `m` is not), and no empty quoted text, and must match at least one byte, so every scan moves on; `grep` and `replace` take matches that do not overlap. An edit's transaction is bounded by its span too | [§4.7](#47-searching), [§4.8](#48-ex-commands), [§4.11](#411-checksums-strings-and-the-inspector), [§5.6](#56-search), [§5.7](#57-background-jobs), [§6](#6-security); D7, D29; P4, P5 |
| H-2 | Agreed for appending: `:Hex write` has no `>>` until `:w >>` exists (D30, [Q14](#12-open-questions-and-later-work)). Byte ranges need no new public item: `WriteRequest` already takes any text and `SaveFormat`, so the private `WriteSpec` gets a byte range beside its range of lines, and the core sends the range's characters with no line break after them. A hex window's buffer is already written in Latin-1, with no BOM and no final line break, and with Unix line endings after D24. A partial write already leaves the modified state and the undo file alone, needs `!` for the buffer's own file (E140), and passes on the buffer's skip-list flag; the plan now says so, and adds that it leaves the saved text alone | [§2.3](#23-not-in-scope), [§4.8](#48-ex-commands), [§5.8](#58-drawing), [§5.9](#59-public-items); D24, D30; P3, P5 |
| H-3 | Agreed, with corrections to part 2. (1) `Editor::cursor_is_valid` gets a rule for hex windows, and leaving hex mode moves the cursor off a line break. `HexView` also loses its own cursor, so that the window's cursor, which every path already moves, is the only one. (2) D25 refuses `:set nobinary`, `:e ++nobin`, and `:e ++enc` while a hex window shows the buffer, and the message names `:Hex off`. Of the other settings the finding names, 'fileencoding' does not apply while 'binary' is set, guru has no 'bomb', and 'fileformat' does apply, which is a bug today that P1 fixes (D24). (3) A table gives what each command does with a character that is not a byte. Commands that compute with bytes refuse it with `HexError::NotByte`, and no code casts it with `as`. `ga`, `g8`, and the inspector say what it is. Hex diff counts it as different from every byte, and `do` and `dp` refuse it | [§4.1](#41-entering-and-leaving-hex-mode), [§4.2](#42-the-screen), [§5.2](#52-byte-buffers), [§5.4](#54-offsets-rows-and-the-cursor), [§5.10](#510-contracts), [§5.11](#511-errors); D24, D25; P1 to P3 |
| H-4 | Agreed. The clipboard carries text as UTF-8 (arboard's `text`, and the base64 of UTF-8 that OSC 52 sends), so a byte above 0x7F reaches other programs as two bytes, and some cut at a NUL. D13 now keeps 'clipboard' out of hex windows: `y` and `p` use the unnamed register whatever `unnamedplus` says, and `+` and `*` carry only ASCII there. `:Hex yank {format} +`, `:Hex put utf8 +`, and `:Hex put raw +` carry other bytes as text. guru already has such a rule: 'clipboard' does not copy the text of files on the persistence skip list | [§3.1](#31-pieces-the-feature-uses), [§4.5](#45-editing), [§4.10](#410-formats), [§5.5](#55-keys-and-edits), [§6](#6-security); D13; P3 |
| M-1 | Agreed. (1) When recovery data was made for another reading, Recover and Show differences first read the file again with the recorded read options. Undoing the recovery then gives back the file's bytes, and the diff compares texts of one reading; `:recover` works the same way. (2) Undo files of format 2 record the reading: the encoding, 'binary', the line ending and BOM the read found, and where the final line break is. They also record a hash of the text. A load requires the same reading, also when the texts are equal ASCII ([Q16](#12-open-questions-and-later-work) asks whether to relax that). (3) The core moves the line break before it asks for the undo file of a file read into a hex window, and asks again if the line break moves while the undo file is read. The hash is checked against the text with and without the moved line break, whichever the history needs. (4) The saved text gets the moved line break | [§3.2](#32-problems-found-while-planning), [§5.2](#52-byte-buffers), [§5.3](#53-the-final-line-break), [§5.8](#58-drawing); P1, P6 |
| M-2 | Agreed. (1) D26: in Replace mode a digit replaces one nibble and keeps the other (`a` over `45` gives `a5`). `<BS>` takes back one digit, `<Esc>` keeps the byte as it shows, and anything else that moves the cursor puts it on a byte's first digit. (2) D27: `<C-a>` and `<C-x>` work on the aligned group the window shows. A short last group, or the part of a group that a selection covers, is a number of its own width. (3) A hex window has no cursor of its own: its cursor is the window's text cursor, and the only position `HexView` holds is `top`, which `map_other_windows` moves through each change as it moves the cursor, so windows cannot disagree. A cursor left past the last byte goes back to it, and the nibble goes back to `High` | [§4.5](#45-editing), [§5.4](#54-offsets-rows-and-the-cursor), [§5.5](#55-keys-and-edits); D26, D27; P1, P3 |
| M-3 | Agreed. (1) D28 lists the subcommands that take a block. The bit operations and `fill` work row by row, with the byte list starting again in each row. `yank`, `checksum`, and `write` take the block's bytes one row after another, and the other subcommands refuse a block. A job's target is a range, or a block given by its rows and columns, never a list of ranges, which for a large block would have millions of entries. (2) D31: the windows of a hex diff show the same number of columns, the fewest that any of them would show | [§4.5](#45-editing), [§4.8](#48-ex-commands), [§4.12](#412-diff), [§5.7](#57-background-jobs), [§5.8](#58-drawing), [§5.10](#510-contracts); D28, D31; P5, P7 |
| M-4 | Agreed. (1) `g8` and the inspector show a character only when `is_unprintable` is false for it and it is at least one column wide, and otherwise show only its code point. `is_unprintable` already covers the bidirectional controls and format characters, but not combining marks, which have no width, so the width check keeps them out. (2) Addresses use checked arithmetic. 'hexoffset' is at most 2⁶³ − 1 and a file at most `[files] max_file_size_mib`, so no address shown can overflow, and an address below 'hexoffset' or past the last byte is `HexError::Address` | [§4.2](#42-the-screen), [§4.3](#43-options), [§4.9](#49-numbers-addresses-and-byte-lists), [§4.11](#411-checksums-strings-and-the-inspector), [§5.4](#54-offsets-rows-and-the-cursor), [§6](#6-security); P2, P6 |
| M-5 | Agreed. (1) The option table's `Rule` gets a set of numbers, so that 'hexgroup' takes only 1, 2, 4, and 8 from `:set`, `:setlocal`, and `[editor]` alike. `Rule` is private, so this needs no approval. (2) Each phase adds its subcommands to `SUBCOMMANDS`, with their help tags and the completion of panes, formats, algorithms, and file names. (3) D29 sets the job rules. One job runs at a time, and a second is refused. Unloading the buffer or closing the window stops a job, and quitting stops it and waits for it, as `stop_all` does for the app's jobs. `:normal`, `:ldo`, lines of commands, macros, and mappings wait for a job they start, as they wait for `:grep`. `:g` and `:v` refuse to run `:Hex` | [§4.3](#43-options), [§4.8](#48-ex-commands), [§5.7](#57-background-jobs), [§5.9](#59-public-items); D29; P2, P4, P5 |
| L-1 | Agreed. `HexError` becomes `Error::Hex`, as `MotionError` is a variant, so `every_error_type_converts_into_the_crate_error` passes without an entry in `NESTED`. `NotLatin1` is split into `NotByte { offset }`, for a character in the buffer, and `RegisterNotBytes { index }`, for one in a register. `{count}go` counts the file's bytes from 1 without 'hexoffset', and `:Hex goto` takes an address as the window shows it, from 0 with 'hexoffset'. The help and the messages say which count they read | [§4.4](#44-moving), [§4.9](#49-numbers-addresses-and-byte-lists), [§5.9](#59-public-items), [§5.11](#511-errors); P2 |
| L-2 | Agreed. `tests/hex_xxd.rs` skips with a `NOTICE:` line locally and fails when `CI` is set, as `tests/diff_vim.rs` does. Every new group but HexPrintable, which links to Normal and is plain by design, joins the list of groups that every built-in theme must style. `generate.vim` lists all nine. Vim has none of them, so the generated themes do not change, which `tests/vim_themes.rs` checks. `tests/themes.rs` keeps passing, because no theme file is added | [§5.8](#58-drawing), [§9](#9-test-plan); P2 |
| Decisions | D1 to D12 and D14 to D22 stay as proposed, with the changes above: D3 now keeps the line break in the text through later reads, and D7 has its bounds. D13 is revised as H-4 asks. Q5 is now D32. Q11 keeps its recommendation, which the review supports | [§11](#11-decisions), [§12](#12-open-questions-and-later-work) |

Where the code differs from the findings:

- H-1: completion lists have limits (1,000 matches in Insert-mode completion, 200 items from a
  language server, and 300 help tags), but quickfix and location lists have none. The only limit
  near them is on a job's output (`[grep] output_limit_mib` and `[make] output_limit_mib`, 64 MiB
  by default). The regex engine's size limit already refuses a pattern such as `??{10000000}`,
  but with a message about the compiled size that does not point at the repetition; the bounds of
  D7 give a message that does.
- H-2: writing a byte range needs no change to `WriteRequest`, the file service, or the
  environments, because the request already carries any text and format. A partial write already
  leaves the buffer's state alone.
- H-3, part 2: 'fileencoding' does not apply to a binary buffer (`save_format` uses the encoding
  the file was read in), and guru has no 'bomb' option. 'fileformat' does apply, which is the bug
  that D24 fixes.

Problems the review did not name, found while answering it:

- `:e ++bin`, `:e ++nobin`, and `:e ++enc` keep the undo history through the reload path, so undo
  can bring back text of another reading ([§3.2](#32-problems-found-while-planning), item 7; D23).
- 'fileformat' applies to binary buffers ([§3.2](#32-problems-found-while-planning), item 6; D24).
- `ChangeSet::map_position` moves a position inside a replaced range to the range's start, so a
  `:Hex xor` would move every mark and cursor inside it ([§3.2](#32-problems-found-while-planning),
  item 8). P1 adds overwrites.
- A reload of a buffer whose line break has moved would add a 0x0A to every earlier state, unless
  the new text's line break moves in too. `:set nobinary` after the move would make
  'fixendofline' write a second line break ([§5.3](#53-the-final-line-break); D25).
- A key typed during an edit job would change the buffer and make the job's result stale, so edit
  jobs hold typed keys (D29).
