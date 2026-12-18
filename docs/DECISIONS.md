# Decisions

## 0001 — Pin GPUI to the `gpui` / `gpui_platform` 0.3.0 pair

**Date:** 2026-12-10
**Status:** Accepted

### Context

GPUI is pre-1.0 and its API moves between releases (AGENTS.md, section 3). We must
pin one exact version and never upgrade without the owner's approval.

Two publish paths exist on crates.io at pin time:

| Crate | Version | Notes |
|---|---|---|
| `gpui` | 0.3.0 | Zed's framework release, Apache-2.0, lib name `gpui` |
| `gpui_platform` | 0.3.0 | Platform backend selector; requires `gpui = "=0.3.0"` |
| `gpui-pre` | 0.3.16 | Newer Zed snapshot (`zed@344bcda`), re-publishes its lib as `gpui` |

### Decision

Pin `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"`.

- `gpui_platform` 0.3.0 pins `gpui` at exactly `=0.3.0`
  (`gpui_platform-0.3.0/Cargo.toml`, `[dependencies.gpui]`), so the pair is
  compatible by construction — no `[patch.crates-io]` entry needed.
- The entry point `gpui_platform::application()` lives in `gpui_platform`
  (`src/gpui_platform.rs:16`), so both crates are required.
- `gpui-pre` 0.3.16 is newer, but using it would mean remapping the lib name and
  satisfying `gpui_platform`'s `=0.3.0` requirement with a patch. Extra moving
  parts for no M0 benefit.

### Consequences

- Both crates are Apache-2.0. Their license text is in the crate sources
  (`LICENSE-APACHE`); add entries to `THIRD_PARTY_LICENSES.md` when that file is
  restored.
- Upgrading GPUI requires an owner-approved change to this decision and to both
  version pins together.
- API names used for the first window (`WindowOptions`, `TitlebarOptions::title`,
  `App::open_window`, `detach_and_log_err`, `QuitMode::Default`) were verified
  against the unpacked 0.3.0 sources under
  `%USERPROFILE%\.cargo\registry\src\index.crates.io-*\gpui-0.3.0\`.

## 0002 — Window title lives on `TitlebarOptions`

**Date:** 2026-12-10
**Status:** Accepted

`WindowOptions` has no top-level `title` field in 0.3.0. The window title is set
via `WindowOptions.titlebar: Some(TitlebarOptions { title: Some("Fasditor".into()), .. })`.
This matters for the custom title bar in M3: keeping the OS title bar for M0 is a
one-line difference (`titlebar: None` plus a custom-drawn row later).

## 0003 — Workspace layout and release profile

**Date:** 2026-12-10
**Status:** Accepted

Root `Cargo.toml` holds the workspace, shared package metadata
(edition 2024, version 0.1.0, MIT license matching `LICENSE`) and the release
profile from AGENTS.md section 11 (`codegen-units = 1`, `lto = true`,
`panic = "abort"`, `strip = true`). Two members only: `crates/core` (pure Rust,
no GPUI) and `crates/app` (GPUI binary named `fasditor`).

`fasditor-app` depends on `fasditor-core` for the shared editing and file types.

- Follow-up (owner request): first-window defaults are now
  1250×780 (was 900×600), the sidebar starts closed and opens
  automatically when a folder is open/restored (manual toggle
  still anytime), and the empty editor shows a centred VS
  Code-style shortcut list (New File / Open File / Open Folder
  with their shortcuts).

## 0004 — Undo history cap: 16 MB of stored text

**Date:** 2026-12-10
**Status:** Accepted (owner ruling, 2026-12-11)

### Context

Undo/redo stores inverse edits (range + removed text + inserted text), never whole
buffer copies, so a long session grows the history in proportion to what was typed
and deleted. Priority 2 in AGENTS.md is low RAM, so the history needs a hard
ceiling.

### Proposal

Cap total stored text (sum of removed + inserted bytes across all undo steps) at
**16 MB** (`HISTORY_CAP_BYTES` in `crates/core/src/history.rs`). When the cap is
exceeded, the **oldest** steps are dropped first; the most recent edits always
survive. The cap is checked after every recorded edit and every redo.

### Why 16 MB

- Comfortably fits a normal editing session on files up to a few MB.
- Bounds worst-case history RAM at roughly 16 MB plus per-step bookkeeping, which
  keeps the 10 MB-file idle target (< 40 MB private) reachable.
- Dropping oldest-first means a user never loses the ability to undo what they
  just did, only very old work.

### Alternatives considered

- Limit by number of steps: simpler but unbounded in bytes (pasting large text).
- Limit per file size: does not account for many small edits.

### Ruling

Adopted as proposed on 2026-12-11. The constant is `HISTORY_CAP_BYTES` in
`crates/core/src/history.rs`; changing the number means changing it there and in
its tests together.

## 0005 — Idle budget instead of literal zero (pinned GPUI repaint clock)

**Date:** 2026-12-11
**Status:** Accepted (owner ruling, 2026-12-11)

### Context

AGENTS.md demands zero work while idle. On the pinned GPUI 0.3.0 that is not
achievable without modifying GPUI (owner already ruled that out): the Windows
platform layer invalidates every window on each vblank, so the process wakes
~60 times per second even though our code adds no timers, polling or animation
and calls `cx.notify()` only on visible change. Measured idle CPU is roughly
0.6–2.2 % of one core depending on state and run (see `docs/PERF.md`).

### Decision

Accept, instead of literal zero:

- Idle CPU **under 2 % of one core** in any window state (focused, unfocused,
  minimized).
- Idle **private memory under 40 MB with a 10 MB file open**.

### Consequences

- Our own code still adds no idle work: no timers, polling loops, file watchers
  or animation frames. The remaining wake-ups are GPUI platform behaviour.
- Short, finite tasks (for example clearing a status-bar notice after 3 s) are
  not idle work and remain allowed.
- If a future measurement breaks this budget, it is a regression to report, not
  to absorb silently. True zero would need a GPUI patch or a different platform
  backend, both requiring explicit owner approval.

## 0006 — `serde_json` in `fasditor-core` for theme parsing

**Date:** 2026-12-11
**Status:** Accepted (owner approval, 2026-12-11)

### Context

M1b loads the built-in themes from JSON (AGENTS.md section 8). Rust's standard
library has no JSON parser, and hand-rolling one — even for this flat,
well-known format — is error-prone and would grow with every theme file
feature. Themes are owner-editable data, so parse errors must be reported
well, which a maintained parser does better than custom code.

### Decision

Add `serde_json = "1"` (locked 1.0.157) to `fasditor-core` only. Parsing,
hex validation and key checking live in `crates/core/src/theme.rs` and are
unit-tested, including against the shipped theme files.

### Consequences

- New transitive dependencies: `itoa`, `ryu`, `memchr` (see
  `THIRD_PARTY_LICENSES.md`). All permissively licensed.
- Binary-size cost is to be measured at the next release build and recorded
  in `docs/PERF.md`; themes parse once at startup, so there is no idle or
  per-frame cost.
- The app crate does not depend on `serde_json` directly; it receives parsed
  `Theme` values from core.

## 0007 — `trash` crate for Recycle Bin deletes

**Date:** 2026-12-12
**Status:** Accepted (owner approval, 2026-12-12)

### Context

AGENTS.md section 2: never permanently delete user files — deleting means
moving to the recycle bin and asking first. The standard library only offers
permanent deletion (`fs::remove_file` / `remove_dir_all`), which would break
that rule, so an OS-level recycle-bin call is needed on Windows and Linux.

### Decision

Add `trash = "5"` (locked 5.4.0, MIT) to `fasditor-app` only — deletes are a
UI-triggered operation, core stays free of it. The crate moves files to the
Windows Recycle Bin or the freedesktop trash on Linux. Deletes run on a
background thread after a confirmation modal; every open tab under a
deleted path closes (owner ruling, 2026-12-12, following VS Code/Sublime),
and the modal warns explicitly when a closing tab has unsaved changes.

### Consequences

- New transitive dependencies include `jiff` (default feature), `log`,
  `scopeguard`, `urlencoding`, and the `windows` crate family already used by
  GPUI's Windows platform layer (see `THIRD_PARTY_LICENSES.md`).
- Binary-size cost is to be measured at the next release build and recorded
  in `docs/PERF.md`.
- Permanent deletion remains impossible through this path by construction:
  the only call site uses `trash::delete`.

## 0008 — `winresource` build-dependency for the Windows exe icon

**Date:** 2026-12-13
**Status:** Accepted (owner approval, 2026-12-13)

### Context

The app logo is `app-logo.png` at the repo root; the previous Tauri build
generated a multi-size `src-tauri/icons/icon.ico` from it. Cargo has no
equivalent icon generation, and a Windows exe needs its icon embedded as a
resource at build time or it shows the default Rust icon in Explorer and
the taskbar.

### Decision

Extract the existing `icon.ico` to `assets/icon.ico` (regenerate manually
if the logo changes) and embed it from `crates/app/build.rs` with
`winresource = "0.1"` (locked 0.1.34, MIT) as a Windows-only
build-dependency. No runtime code depends on it; Linux packaging will use
the PNG through a `.desktop` file later.

### Consequences

- Build-time only: requires the Windows SDK resource compiler, already
  needed to build GPUI on Windows. A failed embed fails the build loudly
  instead of shipping the wrong icon.
- Recorded in `THIRD_PARTY_LICENSES.md`.

## 0009 — App identifier: `com.tasinone.fasditor`

**Date:** 2026-12-13
**Status:** Accepted (owner ruling, 2026-12-13)

The identifier in AGENTS.md section 8 changes from `com.fasditor.tasin` to
`com.tasinone.fasditor` — company segment first, product second. The owner
currently holds `tasin.is-cool.dev` and may buy `tasinone.com` later; this
identifier anticipates that domain and stays fixed either way. Nothing in
code uses it yet — it binds at packaging time (Linux `.desktop` file name,
macOS bundle id, installer identity). Changing it after a first release
would make the OS treat Fasditor as a different app, so it is settled now,
before any packaging exists.

## 0010 — `tiny_http` crate for the live server

**Date:** 2026-12-13
**Status:** Accepted (owner proposal, 2026-12-13)

### Context

AGENTS.md section 8: the live server starts only on demand, serves the
project folder on `127.0.0.1`, stops completely when stopped (no thread, no
socket, no timer), and has no file watcher — saving a file inside the editor
triggers a browser reload. Section 7 adds the safety rules: files only, no
dotfiles, no `..`, no symlink escapes, GET and HEAD only, Host header must be
localhost. That is the only network code allowed in the app.

### Decision

Add `tiny_http = "0.12"` (locked 0.12.0, MIT OR Apache-2.0) to
`fasditor-app` only. Server code lives in `crates/app/src/live_server.rs`.

- Bound to `127.0.0.1:5500` on demand, synchronously at start so a taken
  port reports immediately; the serving loop runs on a background thread
  with `recv_timeout` and checks an `Arc<AtomicBool>` stop flag. Stopping
  ends the thread and frees the socket — nothing remains while off.
- Served root is the project folder (fallback: the active file's folder).
  Starting the server also opens the default browser at the root URL.
  Directories without an `index.html` serve a simple listing page
  (dotfiles hidden) instead of a 404; only truly missing paths 404.
- Reload without a watcher: a save-counter endpoint
  (`/__fasditor_version`) is bumped by every successful in-editor save, and
  a small script injected into served HTML polls it and reloads the page
  when the counter changes.
- HTML larger than 1 MB is served untouched (no injection) to bound memory.

## 0011 — User themes from the app-data themes folder

**Date:** 2026-12-13
**Status:** Accepted (roadmap item, 2026-12-13)

### Context

AGENTS.md section 8: users can drop theme JSON files into a themes folder
and pick them from View > Theme, sorted by name with `Name (2)` for
duplicates. Missing keys fall back to the built-in theme of the same
type. Up to now only the two built-ins existed.

### Decision

- Themes live in `themes/` next to `settings.json` in the app-data
  folder (`%APPDATA%\Fasditor\themes` on Windows). The folder is created
  on demand; "Open Themes Folder" reveals it in the file manager.
- Core gains `parse_user_theme(text, dark, light)`: omitted keys (whole
  sections included) come from the built-in of the document's `type`;
  present-but-invalid values still error. Strict `parse_theme` is
  unchanged for the shipped files.
- Invalid user files are logged and skipped, never fatal. The folder is
  re-read at startup and every time the Theme flyout opens, so dropping
  a file in while the app runs is enough — no restart.
- The active user theme is persisted by file name
  (`Settings.theme_file`, a bare file name only). Picking a built-in
  clears it; `Ctrl+Shift+T` returns to the built-in opposite of the
  current theme's type. A saved file that no longer exists falls back
  to the built-in choice.

## 0012 — Session persistence in `session.json`, last window wins

**Date:** 2026-12-14
**Status:** Accepted (owner request, 2026-12-14)

### Context

Closing and reopening Fasditor lost the working state: project folder,
open tabs (and their groups), expanded tree folders, per-tab
scroll/caret, and the window rectangle. Preferences already persist in
`settings.json`; the session is bulkier, changes for different reasons,
and with several windows open (each window is its own process — New
Window spawns a new instance) must not let one window's cosmetic change
clobber another's tab list.

### Decision

A core `Session` struct persisted as `session.json` next to
`settings.json`, written on every session-relevant change (tab
open/close/activate, split, folder open/close, tree expand/collapse)
and once more with fresh window bounds on window close. Restore happens
at startup before any CLI file argument opens; vanished files/folders
are skipped silently. Untitled tabs and unsaved buffer contents are
never persisted. Concurrent windows race by design: the last save wins,
which is the owner's "remember the last window state" rule. Temp files
carry the pid so simultaneous saves cannot corrupt each other.

### Consequences

- Window rectangles are validated against connected displays at
  restore; an off-screen rectangle (unplugged monitor) re-centers at
  the saved size instead of stranding the window.
- Renaming a file in the sidebar updates the persisted path at the next
  session save, not instantly.
- Preferences (`settings.json`) and session (`session.json`) stay
  separate files, so neither write can clobber the other's data.
- Follow-up (owner report): File > New Window opened a clone of
  the current window (same folder, tabs, splits) because the
  spawned instance ran the normal startup restore. It now spawns
  with `--new-window`: blank session (settings still apply).
  Window bounds use the default size/position in fresh windows.
- Second follow-up (owner report): fresh windows never wrote the
  session at all, so closing the main window first and the new
  window second still restored the *main* window's older state.
  Owner rule: the last window closed wins, whatever its kind.
  Fresh instances therefore stay silent during their life
  (`persist_session` gate in `save_session_now`) and write their
  session exactly once on close (`save_session_on_close`, all
  close paths: command, post-modal continue, and the OS
  should-close path in `begin_window_close`).

## 0013 — Remaining grammars added; markdown block-level only

**Date:** 2026-12-14
**Status:** Accepted (roadmap item 2, 2026-12-14)

TypeScript/TSX, Python, XML, PHP, JSON and Markdown grammars join
HTML/CSS/JavaScript, each behind a `lang-*` cargo feature and enabled
by default. Highlighting uses each grammar's bundled query plus small
Athas-matching overrides (written from Athas's `.scm` files);
tree-sitter-xml ships no query constant, so a compact query follows
its node names. Markdown highlights at block level only (headings,
fences, links) — inline emphasis/code spans need the inline grammar's
injection pass and stay plain for now. SQL remains blocked: no release
compatible with the pinned tree-sitter 0.23 runtime exists yet.

### Consequences

- New transitive dependencies: `ascii`, `chunked_transfer`, `httpdate`,
  `log` (already present via `trash`). All permissively licensed; see
  `THIRD_PARTY_LICENSES.md`.
- Binary-size cost is to be measured at the next release build and recorded
  in `docs/PERF.md`.
- std-only hand-rolled HTTP was rejected: request parsing, header handling
  and connection edge cases are exactly the code a maintained crate already
  handles, and the safety rules are easier to audit on top of it.

## 0014 — Post-0.2.0 triage: deferrals, license, prompt focus

**Date:** 2026-12-14
**Status:** Accepted (owner triage of everything left after 0.2.0)

- **License is GPL-3.0-only.** The `LICENSE` file already carried the GPLv3
  text; the workspace `Cargo.toml` said MIT. Aligned to `GPL-3.0-only`:
  free to use and modify, and modifications must stay free for others.
- **Deferred to the next version (owner does not use them now):** regex
  search, minimap, settings screen. SQL stays skipped (blocked, see 0013).
- **No 5 MB ask-before-open UI.** A 10 MB file opens fine; the core size
  logic stays, and 20/30/50 MB files will be tested at project end to see
  where (if anywhere) problems start.
- **Prompt bar focus follows the click.** Ctrl+F no longer seeds the field
  from the editor selection; clicking in the editor while the prompt is
  open moves keyboard focus to the editor (prompt stays open, Esc closes
  it); clicking inside a prompt field places the caret by mouse; long
  input scrolls inside a fixed-width field instead of widening it.
- **Fold/unfold shortcuts added:** Ctrl+Shift+[ / Ctrl+Shift+]
  (VS Code parity), acting on the innermost block at the caret.
- **Split column widths persist** in `session.json` (`SessionGroup.weight`),
  saved when a divider drag ends and on the usual session saves.
- **`.jsx` maps to JavaScript, `.mts`/`.cts` to TypeScript.** `.jsx` slipped
  through earlier detection and opened as plain text.
- The white-flash-on-open fix waits until after UI polishing (owner order).
  The gutter-dot idea is not needed now; maybe a future version.
  Linux packaging (`.desktop`, hicolor icons, title bar, terminal) waits
  until the editor is actually used on Linux. `assets/icon.ico` is a
  multi-size file (16/24/32/48/64/256), which covers Windows; Linux will
  need PNGs generated from `app-logo.png` at packaging time.

## 0015 — Markdown inline pass; find recompute debounced

**Date:** 2026-12-14
**Status:** Accepted

- **Markdown inline highlighting** now runs (supersedes the block-only
  note in 0013): each `inline` node of the block tree is reparsed with
  `tree_sitter_md::INLINE_LANGUAGE` and highlighted with
  `HIGHLIGHT_QUERY_INLINE`, spans offset back to document bytes —
  exactly the crate's injection query. Block spans keep priority where
  they overlap (a whole heading keeps its colour). Emphasis → italic
  Emphasis colour, strong → Strong, code spans → String, delimiters →
  Punctuation, URIs/labels → Link. Cost: one small fresh parse per
  inline node on the background parse thread; no new dependency.
- **Find-match recompute is debounced (120 ms)** while typing in the
  prompt bar. Recomputing cloned and scanned the whole buffer on every
  keystroke during render, which made held-key typing stick on large
  files. Query edits bump a generation counter; a single finite timer
  (the DECISIONS 0005 pattern) recomputes only when its generation is
  still current. Document edits under an unchanged query, Enter/F3
  navigation and replace still recompute immediately.
- **Prompt fields have real clipboard keys:** Ctrl+C/X/V act on the
  field's own selection (paste strips line breaks); Ctrl+Z/Y stay
  swallowed (fields keep no undo history).

## 0016 — Prompt-field slice oscillation: known issue, parked

**Date:** 2026-12-14
**Status:** Mitigated same day (owner ruling: treat the field as a
normal single-line input, not a terminal). The caret now rides at the
slice's right edge while typing and the slice stays full, which
removes the visible jump/regrow cycle; the budget stays a measured
estimate with a safety factor, so a few percent of under-fill can
remain on very long lines. The pixel-exact measurement described
under "Proper fix" is no longer required for acceptable behaviour
and is dropped unless the wobble still bothers the owner.

### Symptom (current behaviour in all prompt fields)

Typing a long line (past one screenful) in any prompt field: the text
fills the field, then the visible slice jumps so the field is only
partly full with empty space at the right, slowly refills as typing
continues, and jumps again — a repeating slide/partial-empty cycle.
Occasionally characters appear to spill past the field's right border.
No text is ever lost and caret/backspace/click all behave correctly
underneath (verified by the owner); only the *presentation* of the
scrolled slice is wrong.

### Root cause

The field renders a slice of the text sized by a character budget
(`avail`) that estimates the field's real capacity. Two properties
combine badly:

1. **The budget is an estimate.** It is computed from the window
   width minus measured chrome (labels, match count, buttons) at an
   average per-character advance. Real capacity differs by a few
   percent (mixed glyph widths; the match-count text also changes
   width as matches appear/disappear while typing). Budget smaller
   than capacity → the slice never fills the field (empty right
   side). Budget larger → the slice overflows and the caret is
   clipped at the right edge.
2. **The caret anchors at 75% of the slice.** When typing at the end
   pushes the caret past the slice end, the slice start jumps
   forward by 25% of the budget, so the visible character count
   drops by 25% and then regrows — the visible oscillation.

History: the original *freeze* (slice start never advancing, text
accumulating invisibly past the edge) was fixed by deriving the slice
start from the caret during render (`slice_start`) and by measuring
the chrome instead of guessing it. Those fixes are correct but leave
this oscillation, because both still depend on the same estimate.

### Proper fix (when unparked)

Remove estimation entirely: measure the field's actual laid-out width
each frame (GPUI paint/prepaint bounds, stored for the next frame),
shape the slice against that pixel budget, and anchor the caret at
the right edge when typing at the end (standard single-line input
behaviour: a long slice always fills the field, no jumps). Until
then the current behaviour stands — cosmetic only.

## 0017 — Tab-bar action icons; tab arrows removed

**Date:** 2026-12-14
**Status:** Accepted (owner layout request, UI polishing round 1;
placement corrected same day from a VS Code screenshot: the icons
belong on the tab bar, not the title bar)

- **[live server][terminal][split]** now sit at the very right end
  of the tab bar (VS Code style) — one set only, rendered on the
  active group's tab strip, never per group; they act on the active
  group/tab like every other command. The live-server and terminal
  icons moved here from the status bar (the status bar keeps its
  `Live: <port>` indicator while the server runs; clicking it still
  stops the server). Amended same day at the owner's direction: a
  group with no tabs draws no tab bar at all, so with nothing open
  neither the strip nor the icons show (`strip_shown` = has tabs;
  render and hit-testing share the rule). Also amended: splitting
  when the source group's only tab is untitled opens a fresh
  untitled tab in the new group instead of leaving it empty.
  Amended again: the icons must not follow the active group. The
  workspace is two side-by-side holders — the groups area (tab
  bars + editors, which divides on split) and a fixed 88 px icon
  holder at the right edge whose top segment aligns with the tab
  bars (editor-surface filler below it). Split divides only the
  groups area; the holder stays put.
- The tab-strip **arrow buttons are removed**, with their code and
  icon assets (`tab-left.svg`, `tab-right.svg` deleted). The owner
  scrolls tab strips with the mouse wheel, which still works
  (`scroll_tabs` remains for the wheel handler).
- The sidebar header (**EXPLORER** / opened folder name) is now bold.
- AGENTS.md section 8 and the README updated to match. No behaviour
  changes beyond placement: same commands, same shortcuts.

## 0018 — Split duplicates the active tab

**Date:** 2026-12-14
**Status:** Accepted (owner ruling; supersedes the move/fresh-untitled
split rules in 0017). Buffer sharing superseded by 0033.

Split Right now opens a **copy of the active tab** in the new group —
file or untitled — and the source tab stays put (VS Code behaviour
the owner expects: Ctrl+N → Untitled-1 → split → the new group shows
the untitled tab; same for an open index.html). With no active tab
the new group starts empty. This replaces all earlier split rules
(move active tab when 2+ tabs, fresh untitled for a lone untitled,
empty otherwise).

Consequences, accepted knowingly:

- The same file can now be open in two tabs (one per group).
  Opening the file again activates the first instance. Session
  restore no longer de-duplicates paths across groups.
- Copies are **independent buffers** with fresh undo history (the
  modified state carries over). Editing or saving one copy does
  not update the other — unlike VS Code, which shares one model.
  Sharing a Document between tabs is a larger refactor and stays
  parked unless divergence bites in practice.
- AGENTS.md section 8 updated.
- Follow-up (owner ruling): sync-on-save instead of a shared
  document. After a successful save, every other *unmodified* copy
  of the same file reloads from the text just written (fresh undo
  history via `History::reset_clean`, caret/scroll clamped, syntax
  dropped), so clean copies cannot silently diverge or overwrite
  the save. A copy with unsaved changes is never touched and the
  save message says so. Saves that changed during the write do not
  sync. Live mirroring on every keystroke was rejected: it would
  corrupt the sister copies' undo histories, and true sharing means
  splitting `Document` into shared text/undo plus per-view state —
  a refactor disproportionate to the benefit.
- The same reload path built **Revert File** properly (it was still
  a stub message): reload from disk on a background thread, with a
  confirmation modal when the tab is modified, immediate when
  clean, refusing to discard typing that raced a direct revert.

## 0019 — Menu hover pill is state-driven; UI text −1 px in places

**Date:** 2026-12-14
**Status:** Accepted (owner UI polishing round 2)

- The menu-title hover pill did not appear on plain hover (only
  while a menu was open): GPUI's `.hover()` style alone does not
  fire for the pill here. The pill background is now driven by
  tracked state (`hovered_menu`, set from the titles' existing
  `on_hover` handlers — the same pattern as the tab close buttons),
  so it highlights on hover and while open, including while
  sweeping across menus.
- Menu titles, dropdown and context-menu items, tab names, and
  sidebar tree rows drop from 13 px to 12 px (owner preference).
  Everything else stays 13 px; row heights unchanged. AGENTS.md
  section 8 fonts line updated.

## 0020 — Dropdown aligned by measurement; Medium titles/active tab

**Date:** 2026-12-15
**Status:** Accepted (owner UI polishing round 3)

- The menu dropdown's X was estimated (`chars × 7 px` from the old
  13 px titles), so it opened noticeably off its menu text. It is
  now measured from the shaped title widths (logo slot + preceding
  titles, aligned to the pill edge), so the dropdown opens right
  under its menu text like VS Code.
- Menu titles render in Inter **SemiBold** (600) — firmer,
  matching the VS Code menubar look in the owner's screenshot;
  dropdown items stay Regular. The active tab's label is SemiBold
  too, on top of its existing brighter colour (inactive tabs stay
  Regular + muted). (First tried Medium (500): indistinguishable
  from Regular at 12 px in practice, so SemiBold — still far from
  Bold's heaviness. The weight is set on the element holding the
  text, the pattern the sidebar's Bold header already proves.)
  AGENTS.md section 8 fonts line updated.
- Follow-up same day: the dropdown aligns just left of the menu
  *text* (pill padding − 2 px optical inset, as in the owner's
  screenshot), and the active tab's label takes the theme **accent**
  colour (inactive tabs stay muted) so it stands apart at a glance.
- Second follow-up (owner spec): the dropdown now anchors to the
  clicked menu title's **actual painted left edge** — the title
  bar's `on_children_prepainted` listener (GPUI 0.3.0) records each
  title's window X every frame into `menu_title_xs`; the card's
  left edge equals the button's left edge and its top touches the
  titlebar's bottom edge (titles are full-height), like VS Code.
  The measured-width estimate remains only as a pre-first-frame
  fallback. Also per owner: the active tab's label weight returns
  to **Normal** (accent colour kept); menu titles stay SemiBold.
  AGENTS.md section 8 fonts line updated.
- Third follow-up (owner report, after the compact hover pill): the
  dropdown opened at the title bar's bottom instead of right under
  the hover pill. Structural cause: it still anchored to the
  full-height title container (fixed 32 px top). Each title's
  prepaint listener now records its pill's painted left and bottom
  edges (`menu_pill_bounds`), and the card anchors there, so it opens
  right under the hover area as in VS Code; the Appearance flyout
  follows the card top. Fallbacks cover only before first paint.
  (Supersedes the title-left / titlebar-bottom anchoring above.)
- Follow-up (owner request): VS Code-style hover boxes on the
  tab-bar holder icons and the sidebar header icons — a small
  22 px rounded highlight (`ui.hover`) hugging the glyph, icon
  brightening to `ui.text` on hover, driven by shared
  `hovered_toolbar_button` state (the `.hover()` style alone does
  not fire reliably on these divs). Glyphs unified at 16 px in both
  places, matching VS Code's codicons (tab-bar glyphs were 14 px).
  Sidebar tree rows got the matching row hover (`ui.hover` under
  the mouse, `ui.selected` still wins for the selected row),
  path-keyed state like the other hovers.
- Follow-up (owner request): dropdowns match the pill rounding —
  6 px rounded card and flyout, 4 px rounded item hover; the
  checked marker is now a ✓ checkmark in `ui.text` (was an accent
  dot); submenu rows (Appearance) show a › arrow in the shortcut
  slot. Find menu labels dropped "Toggle" ("Match Case", "Regular
  Expression", "Whole Word"). Also fixed: the Appearance row's
  registry label said "Theme", contradicting the spec — now
  "Appearance". Context menus (sidebar right-click) unchanged.
- Follow-up (owner request): Find/Replace prompt bar restructured
  VS Code-style — toggles + match count on the left, and a
  right-aligned block holding label + fixed-width (320 px) field +
  buttons. Both fields share the width and start at the same x
  (68 px right-justified label slots; a 68 px spacer before the
  Find row's close button compensates for the wider Replace
  buttons, 84 px fixed each; prev/next stay 28 px icon buttons).
  Field char budgets now derive from the fixed width, not the
  window width (the window-minus-chrome estimate is gone for these
  two fields; Input mode unchanged). Prev/Next are 84 px text
  buttons like Replace/Replace All (were ▲▼ icon buttons); the ×
  close keeps its own separated column at the right edge (the
  Replace row leaves that column empty, keeping fields aligned).
  Follow-up (owner request): both fields now stretch (`flex_1`)
  to fill the block rather than a fixed 320 px — equal widths
  because trailing button groups total the same in both rows; the
  big gap before × is gone (standard 8 px gap; the compensating
  spacer moved to the Replace row's trailing column). Char budgets
  are window-derived again (measured chrome), as before the fixed
  width. Correction (owner report): with stretched fields, the
  Find row's left block (toggles + count) made its field shorter
  than the Replace field — trailing-width spacers equalize only
  the right side. Both rows now live in ONE shared right block
  (the horizontal structure is label + field + buttons in each
  row), so the left side cannot affect either field: widths and
  left edges match by construction. Budget chrome total is
  unchanged (same fixed elements, regrouped).
- Follow-up (owner request): Input-mode validation errors (empty
  name, invalid characters, already exists, bad line number) no
  longer render beside the prompt field; they show in the status
  bar message area as errors (6 s), updated only when the message
  changes and cleared when the input turns valid or the prompt
  closes. `prompt.error` remains the internal Enter gate. Find's
  inline regex error is unchanged (it sits in the count slot).

## 0021 — Thin auto-hide scrollbars (sidebar, editor V+H)

**Date:** 2026-12-15
**Status:** Accepted (owner request)

- The sidebar tree and each editor column get a **6 px** scrollbar
  thumb (12 px hit strip), shown only while scrolling or while the
  mouse hovers it, hiding 1.2 s after the last activity. Visibility
  is woken from the existing wheel handlers and the root mouse-move
  hover hit-test; the hide is one finite timer per wake (DECISIONS
  0005 pattern, per-kind generation counters) — no idle timers, no
  polling. Thumbs are draggable (mouse down in the strip, root
  mouse-move/up drive the drag, same pattern as the sidebar divider).
- Editor bars are painted quads in the element pass (last, so text
  never shows through); the sidebar thumb is an absolute div so it
  can stop propagation on its own press. Colour derives from the
  theme's `lineNumber` / `textMuted` keys at 45% alpha (70% hovered)
  — no new theme keys, no hard-coded palette.
- Geometry: vertical uses logical lines (exact without wrap/folds,
  indicative with them); horizontal (wrap off only) uses a
  per-document longest-line cache keyed by history revision,
  refreshed in prepaint so scroll frames never rescan the file.
- Keyboard-driven scrolling (typing past the viewport, Page Up/Down)
  does not wake the bars yet — wheel, hover and drag only. Noted as
  a possible follow-up, not a bug.
- Follow-up (owner report): the rightmost column's thumb painted at
  that column's own right edge floated 88 px in from the window edge,
  over the icon holder's editor-coloured filler — reading as a
  minimap reserve. The last column's vertical thumb now paints in
  the holder filler at the true window edge (hit-strip included);
  other columns keep theirs at their own edge. (The holder column
  itself is the owner's DECISIONS 0017 design and stays.)
- Second follow-up (owner report): the sidebar thumb could paint
  below the sidebar into the status bar. Root cause: its track
  height was derived from `self.viewport.1` (active editor height,
  refreshed in prepaint — one frame behind render and short by the
  tab strip), so estimated offsets could overrun the real sidebar
  box. The thumb now paints from a GPUI canvas in a 12 px strip
  beside the row list, using its own exact layout bounds; the strip
  is in-flow (present whenever the tree overflows), so geometry is
  exact by construction. The status bar layout was never wrong —
  it is its own 24 px div below the flex_1 workspace.
- Third follow-up (owner report, same class of bug): tab-strip
  wheel scrolling clamped against an estimated total width
  (`chars × 7 px` per tab), which overestimates — tabs could scroll
  past the content end, leaving empty strip between the last tab
  and the icon holder. The strip row now records its painted total
  width via `on_children_prepainted` (per-group cell, same pattern
  as `menu_title_xs`); the estimate remains only as a
  pre-first-frame fallback. At max scroll the last tab now ends
  flush at the holder's left edge.
- Fourth follow-up (owner report): with the thumb fixed at the
  window edge, the active-line highlight still stopped at the
  editor column's edge (the holder filler), reading as not filling
  to the edge. The holder filler now also paints the rightmost
  column's active-line band continuation (row found by the same
  `clamped_scroll`/`step_visual` walk the editor uses, so wrap and
  folds stay aligned), under the scrollbar thumb. Non-rightmost
  columns are unchanged: their band correctly ends at the divider.
- Fifth follow-up (owner report): the band started at the gutter
  edge, so it poked `TEXT_PADDING` px left of the text start and
  overlapped the caret's column-0 position. It now starts at the
  text edge (`text_left`), aligned with where text and the caret
  begin; the right end and the filler continuation are unchanged.
- Sixth follow-up (owner report): the filler continuation floated a
  few rows above the real band. Its row walk used
  `clamped_scroll`/`step_visual`, which wrap at the active group's
  width, while the paint pass wraps each column at its own width —
  in a split view the segment counts between scroll-top and caret
  drifted apart. It also painted for the rightmost group even when
  inactive, where the editor draws no band at all. The walk now
  mirrors the paint pass exactly (per-group wrap width, raw scroll
  start, folded lines skipped uncounted, active-group and
  empty-selection gates) and covers every visible segment row of
  the caret line, not just the first.
- Seventh follow-up (owner report): the vertical thumb reached the
  track bottom while the editor could still scroll further — up to
  the last line sitting at the top above an empty editor. Root
  cause: every scroll writer clamped to the last *line*, while the
  thumb ratio assumes the last *page* fills the viewport. Scroll
  positions now clamp to one shared `Document::max_scroll_start`
  (largest first-visible line/segment that still fills the
  viewport, fold-aware, wrap-aware) at all writers — wheel (both
  branches), keyboard paging, caret-into-view, scrollbar drag, and
  after external reloads (revert, sister sync, session restore).
  Thumb geometry and the clamp now share the paint pass's
  ceil-based visible-row count, so in the unwrapped case the thumb
  bottoms out exactly at maximum scroll. The horizontal thumb had
  the same class of mismatch (its content width included a padding
  term the scroll clamp did not); geometry, drag, and clamp now
  share one content definition. Dragging itself was sound and is
  kept — no slimming needed.
- Eighth follow-up (owner report): the horizontal scroll still
  stopped after a few characters. Root cause: the wheel clamp and
  the caret/resize reclamp measured the longest line over the
  *visible* lines only (`caret_and_longest` and two inline copies),
  while the thumb geometry and drag used the whole-file cache — so
  the wheel hit a much smaller maximum than the thumb promised,
  and caret movement snapped a dragged scroll back. All three scan
  sites now read the one revision-gated whole-file cache
  (`active_longest_chars`); there is a single longest-line source.
  (A panel-coloured holder filler was tried and reverted the same
  day: the visible seam read worse than the seamless editor colour,
  which — with the overscroll gone — no longer looks like an empty
  reserve.)
- Ninth follow-up (owner report): the holder column itself was the
  "empty minimap" area — 88 px of editor colour below the icons,
  taken from every editor column's width. Amends 0017: the holder
  is now only a tab-bar-row overlay at the workspace's top-right
  corner (absolute, over the last group's strip end; that strip's
  scrollable width reserves it). Editor columns run the full width
  to the window edge, so the rightmost vertical thumb paints in
  its own element at the window edge and the active-line band
  reaches it natively — deleting the filler band walk, the holder
  thumb div, the holder-edge hit-test special case, and the
  element-side thumb suppression (~130 lines net removed in this
  round). Icons, active-group semantics, and the hidden-when-no-
  tabs rule are unchanged.
- Tenth follow-up (owner report, DBG-assisted): horizontal wheel
  and drag scrolling fought an invisible reset. `on_resize` runs
  from the element prepaint every frame and unconditionally
  reclamped `scroll_x` to keep the caret in view — so a wheel notch
  scrolled right and the very next repaint snapped it back toward
  the caret (flicker, "stuck" values, thumb stationary while the
  drag math in flight showed large offsets). It also made
  tab-switch/click readings jump. `on_resize` now reclamps only
  when the group's size actually changed; genuine resizes still
  drop dead space, and tab-switch caret-into-view (its own call
  site) is unchanged.
- Eleventh follow-up (owner report): the horizontal thumb reached
  the right edge while the last characters were still clipped.
  Root cause: horizontal content width is `chars * advance`, but
  syntax runs requested theme bold/italic faces that are not
  bundled; GPUI silently substituted a wider proportional system
  fallback for those spans, so the shaped line was wider than the
  scroll maximum. Editor runs now stay on the bundled JetBrains
  Mono Regular face and use only the theme's syntax colour,
  keeping every glyph on the measured monospace grid (also removes
  the silent font fallback).
  Same-day correction (owner supplied the font files): the real
  JetBrains Mono Bold/Italic/BoldItalic faces are now bundled and
  registered, and editor runs again take the theme's bold/italic
  faces — same advance in every face, so the grid stays exact and
  bold/italic syntax renders as designed. Cost: ~580 KB of binary
  (inside the 10% PERF budget); re-measure at the next release
  build.
  Deliberately not bundled from the same source folder: the Inter
  italic faces and SymbolsNerdFontMono. No code requests italic UI
  text or Nerd Font glyphs (icons are SVG), so they stay out of
  the binary until a feature actually asks for them — the rule is
  "bundle only what is requested" (also recorded in `font.rs`).
- Twelfth follow-up (owner report): the sidebar thumb reached the
  track bottom while files below remained unreachable. Visible-row
  counts were estimated from the *editor's* viewport height minus
  a magic 30 px, so render window, wheel clamp, and thumb geometry
  could disagree by a row or two. The list's own laid-out height is
  now recorded in prepaint (`sidebar_list_height`) and every
  consumer shares `sidebar_visible_rows()`; the wheel clamp also
  stops at the last full page instead of the last row, so stored
  scroll never dead-travels past the render cap.
- Thirteenth follow-up (owner report): when the tree overflowed, the
  in-flow 12 px scrollbar strip stole width from the row list, so
  row hover/selection bands stopped short of the sidebar's right
  edge (a panel-coloured gap under the transparent strip). The strip
  is now an absolute overlay on the body's right edge; the list spans
  the full sidebar width and the thumb paints on top of the row
  background.

## 0022 — Tree level reloads preserve expanded folders

**Date:** 2026-12-15
**Status:** Accepted (owner bug report)

- Root-level rename/delete/create (and Save As into the root)
  collapsed every expanded folder: reloading the root level
  replaced `tree_roots` with fresh nodes (`expanded: false`), while
  subfolder reloads only replaced that folder's children and so
  appeared to work. Root cause was in `apply_tree_entries`, not in
  the operations. Reloads now carry expansion (and already-loaded
  children) over for surviving paths (`carry_expansion`, both the
  root and per-folder branches — the latter also preserves expanded
  grandchild folders). Expanded folders whose children were never
  loaded are queued for a load. Intentional resets (Open/Close
  Folder, Collapse All) are unchanged.

## 0023 — Git integration deferred to the next version

**Date:** 2026-12-16
**Status:** Accepted (owner request, deferred like 0014's items)

- Git support is wanted in the next version (the AGENTS.md
  section 9 out-of-scope line is lifted for this, on that
  schedule): it uses the system-installed `git` via
  `std::process::Command` args — no bundled git, no new
  dependency, no binary growth, no idle cost (status refreshes
  only on events: folder open, save, file ops, commit; never
  polled or watched). No `.git` folder or no git binary means
  the feature stays invisible.
- Planned pieces, in build order: (1) sidebar decorations —
  modified/untracked markers in theme `warning`/`success`
  colours, folder dots for dirty descendants, from
  `git status --porcelain -z` parsed in core; (2) a commit box
  (message field + Commit button, commit-all semantics for v1)
  in the same panel area; (3) a linear commit timeline
  (`git log`) with revert-to-commit.
- Open owner decisions when built: panel placement (sidebar tab
  vs bottom panel), revert semantics (`reset --hard` behind a
  dirty-tree refusal + confirmation, vs safe `git revert`
  creating a new commit), and staging scope (commit-all vs
  per-file staging UI).

## 0024 — Three editor bug fixes: horizontal scroll, colour stability, big-file typing

**Date:** 2026-12-16
**Status:** Accepted (owner bug reports)

- **Caret scrolling past the right edge** (commit b5da6bc):
  `render` overwrote the per-column viewport mirror with the whole window
  size every frame, and `on_resize` skipped refreshing the mirror when the
  size was unchanged. Key handlers therefore measured the caret against the
  window instead of the text column, so horizontal scroll began only after
  the caret passed the window's right edge. `window_size` (menus, sidebar)
  and `viewport` (active column) are now separate; the context menu clamps
  against the window and the sidebar scrollbar hover uses the measured list
  height, not the editor viewport.
- **Syntax colours shifting while typing** (highlight pipeline):
  (1) `line_runs` found spans straddling a line with a bounded 16-span
  lookback that stopped at the first non-straddling span, so later lines of
  multi-line constructs (JS templates, Python triple-quoted strings) lost
  their colour and flipped as inner spans appeared/disappeared. Parsed spans
  are now normalised once (`resolve_overlaps`) into a sorted, disjoint list
  and `line_runs` uses one binary search for the single possible straddler.
  (2) `adjust_spans` dropped every span an edit touched, blanking the whole
  remaining multi-line token until the background parse landed; boundary
  offsets now map through the edit so the token stays coloured. (3) Undo,
  redo, reload and language change while a parse was running let the stale
  parse result seed the next incremental parse with a tree from old text;
  `parse_epoch` now discards those results.
- **Typing lag in large files**: the per-keystroke UI-thread cost was
  O(file): `fold_ranges` allocated a line String and rescanned to each
  block end (O(lines²)), the longest-line scan indexed the rope per line, and
  every edit cloned the whole span vector. `fold_ranges` is now one
  chunked-rope pass with a stack, `longest_line_chars` is one chunked pass,
  span adjustment runs in place through `Arc::make_mut`, and the longest /
  fold caches carry forward across single-line edits that cannot change them
  (indent/blankness profile unchanged, longest length tracked). The buffer
  is flattened to text on the parse thread instead of the UI thread, and the
  shaped-line cache keeps only the rows on screen. A 20k-line JS file in a
  release build went from ~30 ms per keystroke of UI work to ~3 ms
  (fold 11→1.6 ms, longest 15→0.8 ms, spans 2.4→0.4 ms); the background
  whole-tree highlight query (~300 ms per parse there) remains, but no
  longer blocks the UI thread.

## 0025 — Visible-range highlighting and synchronous small-file reparse

**Date:** 2026-12-17
**Status:** Accepted (owner request, comparing Athas editor)

- **Typed characters flashed plain** because every keystroke cleared the old
  spans and waited for a background parse that also ran the highlight query
  over the whole file. Athas reparses small files synchronously before paint
  and queries only the visible byte range. We adopted both ideas:
  `SYNC_PARSE_LIMIT = 64 KB` reparses small buffers (with an existing tree)
  immediately in `maybe_reparse_group` before the frame paints; larger buffers
  and first parses stay on the background thread. The threshold is
  conservative for debug builds (measured release incremental parse: 0.044 ms
  on a 43 KB HTML file, 3.18 ms on a 102 KB JS file); AGENTS.md section 5 now
  records this small-buffer exception.
- **Highlight queries only cover visible lines**: `parse_tree` now uses the
  rope directly (`TextBuffer::bytes_from`) instead of flattening the whole
  buffer; `highlight(language, buffer, tree, range)` runs each cached query
  with `QueryCursor::set_byte_range` and clamps captures to the range. The
  editor caches visible spans per document keyed by buffer revision, syntax
  generation and byte range, so idle repaints do no query work. Whole-file
  span vectors, `adjust_spans_in_place` and their tests were removed.
- **Error-line fallback kept** but limited to ERROR nodes intersecting the
  requested range. This keeps the HTML/JS error-recovery fixes from 0024 and
  the open-quote fix without scanning the whole file on every visible query.
- **Measured (release, 50 visible lines)**: visible highlight ~0.15 ms HTML,
  ~0.54 ms synthetic JS; previously the whole-file query took ~300 ms on a
  20k-line JS file. Stored tree stays available while a background parse runs
  (cloned as the incremental base), so large files keep coloured while the
  parse is in flight.

## 0026 — Indentation guides

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Painted 1 px vertical guide lines at every indent level in the leading
  whitespace of visible rows only. The column positions come from the
  document's detected indentation (`Indent::width`), with tabs advancing to
  the next tab stop; guides align with shaped glyph positions so zoom, tabs
  and mixed whitespace stay aligned.
- Drawn in the existing `ui.lineNumber` colour at 0.4 alpha (no new theme key
  or asset), behind selection/search/text and above the active-line band.
  Wrapped continuation rows draw no guides. Empty or whitespace-only rows
  continue guides using the deepest of their own indentation and the nearest
  non-blank rows above/below, so vertical lines never break at blank lines.
  No state, parsing or idle work is added: guides are computed per visible row
  while rows are built each frame.

## 0027 — Smart Backspace in indentation

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- `edit::backspace` now takes the document's `Indent`. When the caret is at
  the end of a line's leading whitespace (spaces/tabs only from line start to
  the caret), it removes one indentation step: spaces snap back to the
  previous indent-width column (e.g. 4 spaces at width 4, or 2 spaces to step
  from column 6 to 4) and tab indentation removes one tab. Mid-indentation
  only the spaces before the caret go; after code, at line start (joining
  lines) and with a selection, Backspace behaves as before.
- The app passes `document.indent` on the Backspace path; undo coalescing still
  works because consecutive removals touch adjacent ranges.

## 0028 — Sidebar file-type icons

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Added the 19 icons supplied by the owner to `assets/icons/` (11.3 KB
  total): 17 from the Material Icon Theme 3.6.0 enhanced fork (MIT) and 2
  Lucide icons (`file-exclamation`, `file-text`, ISC), with licence entries
  added to `THIRD_PARTY_LICENSES.md`.
- Pure mapping in `core::file_icon` selects the kind from filename and
  extension: 9 language icons (including jsx -> JavaScript, mts/cts/tsx ->
  TypeScript, jsonl -> JSON), image/video/audio/font, config files, git
  dotfiles, readme and license names, `file-text` for openable unknown files
  (e.g. `.env.example`), and `file-exclamation` for known binary/unsupported
  types (e.g. `.zip`, `.jks`). `.svg` uses the image icon; `.env` is config.
- File rows paint the icon in the existing 14 px leading slot (folders keep
  their chevron there). GPUI renders SVGs as alpha masks tinted with
  `text_color`, so each kind maps to an existing theme syntax colour (muted
  for text, error for unsupported) — no hard-coded colours or new font.

## 0029 — Sidebar tree guides and updated JS/Markdown icons

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Replaced `javascript.svg` and `markdown.svg` with the owner's newer icons;
  the new Bootstrap Icons Markdown SVG was given the previous icon's
  `#42a5f5` fill (licence entry added).
- Sidebar rows now draw 1 px vertical guide lines at each ancestor depth
  (`x = 12 + level*14 + 7`) using the `ui.lineNumber` colour (the same tint as
  folder chevrons), for both folders and files, so nesting stays subtle but
  readable through the active-row highlight in both themes. Painted only for
  visible rows; the tree starts at 12 px left padding.

## 0030 — Error tab warning icon

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Unsupported/large/unreadable file tabs no longer print `Can't open
  <path>.`; they show a 44 px yellow `ui.warning` Lucide warning triangle
  above the reason (`Only UTF-8 text files are supported.`, `File is larger
  than 100 MB.`, or the OS detail), centred and clipped inside the editor
  column with single-line ellipsis so long messages cannot overlap the
  sidebar.

## 0031 — Lazy git status badges in the sidebar

**Date:** 2026-12-17
**Status:** Accepted (owner request; first step toward a future git panel)

- When the open folder is inside a git repository, file rows show a small
  `M` (modified: any tracked change) in `ui.warning` or `U` (untracked) in
  `ui.success` (Lucide `letter-m`/`letter-u`, 11 px). Folder rows aggregate
  their children (modified wins over untracked) and show a 6 px coloured dot
  instead of an icon: `ui.warning` for modified, `ui.success` for untracked.
- Status is lazy and event-driven: one off-thread `git status --porcelain=v1
  -z --untracked-files=all -- .` on folder open (after `rev-parse
  --show-prefix` once), then only after saves inside the project and sidebar
  create/rename/delete. Non-repo folders are marked disabled after the first
  failed probe and trigger nothing further; no timer, watcher or poll runs
  while idle. Requests during an in-flight check coalesce to one rerun.
- No new dependency: `git` is invoked through `std::process::Command`
  arguments with `GIT_OPTIONAL_LOCKS=0` and closed stdin. Parsing and the
  path/ancestor index live in `core::git_status` with unit tests.

## 0032 — External tree refresh, split-save highlight flash, license URL

**Date:** 2026-12-17
**Status:** Accepted (owner-reported fixes)

- Sidebar external changes: on window activation, sidebar hover entry, or
  showing the sidebar, the editor reloads the project root and every
  already-expanded, loaded folder level in one background task, preserving
  expansion through `carry_expansion`. Coalesced by a folder sequence number
  plus a rerun flag while in flight; no watcher or timer. Git status is also
  refreshed on those events when the folder was already confirmed as a repo.
- Split-copy save flash: `Document::invalidate_syntax` now sets
  `sync_parse_needed`; for small buffers (<= `SYNC_PARSE_LIMIT`) the next
  render parses synchronously before paint even when no old tree remains.
  Reloaded clean sister copies (and undo/redo/revert/language invalidations)
  therefore keep their colours without flashing plain text. Large files still
  parse on the background thread.
- Help > View License now opens
  `https://github.com/tasinone/Fasditor/blob/main/LICENSE`.
- Split copies were independent buffers at this point (DECISIONS 0018); this
  was superseded by DECISIONS 0033 (shared live file model).

## 0033 — Split views share one live file model

**Date:** 2026-12-17
**Status:** Accepted (owner request; supersedes the independent-buffer
ruling in DECISIONS 0018)

- Every tab (`Document`) is now a per-view wrapper around
  `Rc<RefCell<SharedFile>>`. `SharedFile` holds the text buffer, undo/redo
  history, path/title/language/indent/BOM, save-in-progress flag, syntax
  tree/parse state and longest-line cache. `Document` keeps per-view
  selection, IME marked range, scroll position, folds and visible-highlight
  cache.
- Split Right duplicates the shared handle + view state instead of cloning
  the buffer/history. Session restore shares a ready model when the same
  path appears in several groups. Save As and rename update the shared
  identity and every matching tab path.
- Editing in one view updates all views live; undo/redo is shared; saving
  from any view saves the one buffer. `sync_sister_tabs` and the
  dirty-sister status warning are removed. Sister views clamp caret/scroll
  into the new text after edits/undo/revert and keep their own folds/scroll.
- Background parse/save callbacks address the shared model directly (via
  its `Rc`), so closing one view never strands the other view's parse or
  save state.

## 0034 — Borderless chrome with the divider on the sidebar side

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Removed the title-bar bottom border, status-bar top border, and the
  sidebar-header, tab-strip and tab-icon-holder bottom borders. The
  sidebar-to-editor divider has no hairline: its 5 px handle sits on the
  sidebar's right side with the panel colour, so the sidebar and editor
  meet directly with no gap on the editor/tab-strip side and hovering
  highlights the whole handle.
- A group divider's top row paints the panel colour when both adjacent
  groups show tab strips, so the two tab strips meet seamlessly across it;
  group hover keeps the whole divider's hover highlight uniform.

## 0035 - Scroll beyond the last line

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Vertical scrolling may now put the last visible line at the top of the
  viewport, leaving empty space below (standard editor behaviour). The
  wheel, scrollbar drag, drag-autoscroll and caret clamping all share the
  new `max_scroll_start`; the vertical scrollbar extent includes the empty
  tail so the thumb tracks the full range.

## 0036 - Windows install script and context menu

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- Context menu entries and file associations are written by
  `scripts/install-windows.ps1`, not by the app at runtime: they belong to
  an install, and keeping them out of the binary means no registry writes,
  no startup work and no new crate. The script copies the release exe to
  `%LOCALAPPDATA%\Programs\Fasditor`, adds a Start Menu shortcut, and
  writes per-user HKCU keys for `Open with Fasditor` on files, folders and
  folder background, an `Applications` entry for the "Open with" dialog,
  and a `Capabilities` block for Settings > Default apps. `-Uninstall`
  removes exactly what it created.
- A directory passed on the command line (the folder context-menu
  entries) opens as the project folder instead of being treated as a
  file.

## 0037 - Windows installers (Inno Setup and WiX)

**Date:** 2026-12-17
**Status:** Accepted (owner request)

- `scripts/build-installers.ps1` produces both a per-user Inno Setup
  `Fasditor_<version>_x64-setup.exe` and a per-user WiX 3
  `Fasditor_<version>_x64_en-US.msi` in `dist/` (git-ignored). Both install to
  `%LOCALAPPDATA%\Programs\Fasditor`, add the Start Menu shortcut, and write
  the same HKCU context-menu and file-association keys as
  `scripts/install-windows.ps1`; both uninstall cleanly (the Inno wizard
  lets the user skip the Explorer integration tasks, the MSI always writes
  them). No installer tooling is bundled with the app: Inno Setup and the
  WiX 3 binaries are build-machine prerequisites only, and the app itself
  still performs no registry writes.

## 0038 - MSI uses a clean per-machine wizard and installs only the exe

**Date:** 2026-12-18
**Status:** Accepted (owner request)

- The MSI is now a per-machine package (`Program Files\Fasditor`) using
  `WixUI_InstallDir` with the license page skipped: Welcome -> Destination
  Folder -> Ready (Install) -> Progress -> Exit, with a checked-by-default
  "Launch Fasditor" checkbox.
- It installs only `fasditor.exe` (plus Start Menu/desktop shortcuts and
  HKLM registry entries for context menu and associations); LICENSE and
  README are no longer shipped in the MSI.
- The build links `WixUIExtension` for the standard wizard dialogs.

## 0039 - Inline color swatches behind hex/rgb/rgba literals

**Date:** 2026-12-18
**Status:** Accepted (owner request)

- `fasditor-core::color::find_color_literals` scans a line for `#rgb`,
  `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(...)` and `rgba(...)` (comma or
  space/slash syntax, numeric or percentage channels/alpha) and returns
  byte ranges plus parsed `Color` values.
- `editor_element` scans only visible row segments and paints a rounded
  background swatch behind each literal before search/selection and text.
  The literal drops its syntax colour/style and uses the base text colour so
  it stays readable over the swatch. All layout/caret/hit-testing stay
  unchanged.
- Scan-on-paint keeps the feature visible-lines-only with no cache or idle
  work; named colours, variables, hsl/oklch and `0x` literals are out of
  scope for v1.
