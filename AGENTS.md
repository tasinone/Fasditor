Instructions for AI coding agents working in this repository. Read this file fully before every task.

## 1. What this project is

Fasditor is a small, fast desktop code editor written in **Rust with GPUI** (no WebView, no Electron, no Tauri). It is a from-scratch rebuild of an earlier Tauri + CodeMirror version. The old version is only a reference for behavior; do not port its code.

**Owner priorities, in order:**

1. Fast startup and instant response
2. Low RAM and CPU use (zero work while idle)
3. Small size on disk
4. Small, readable, well-structured code ("low code")
5. Easy to add features later

When priorities conflict, the lower number wins. Less code beats clever code. A feature that costs startup time, idle memory or binary size must justify itself.

## 2. Hard rules (never break these)

- **Idle means zero work.** No timers, polling loops, file watchers or animation frames while nothing is happening. Short tasks that finish are fine.
- **Never lose user data.** Unsaved changes always prompt before closing a tab, window or the app. Save by writing a temp file in the same folder, then renaming it over the original. Never permanently delete user files: deleting means moving to the recycle bin and asks first.
- **No network access, telemetry, auto-update or analytics** unless the owner asks for it explicitly. The only allowed network code is the live server, bound to `127.0.0.1` only.
- **Never build shell command strings.** Pass paths and arguments only through `std::process::Command` arguments.
- **No `unwrap()` or `expect()` outside tests** unless the invariant is documented in a comment. A bad file or a failed operation must show a short message, not crash the app.

## 3. Tech stack

- Rust (stable), GPUI for windowing, rendering and input. Targets: **Windows 10+ and Linux**.
- Defaults (ask the owner before replacing them):
  - Text buffer: `ropey`
  - Syntax highlighting: `tree-sitter` with a small curated set of grammars behind cargo features. Add languages one at a time and note the binary-size cost.
  - Recycle bin: `trash`
  - `encoding_rs` only when encoding support is added (see section 10)
- Do not add an async runtime (no `tokio`) unless the owner approves. Use what GPUI provides.

### GPUI notes

- GPUI is **pre-1.0 and changes often**. Pin one exact version or commit in `Cargo.toml` and record it in `docs/DECISIONS.md`. Never upgrade it without asking.
- Documentation is thin. Read the source and examples of the pinned version. **Do not invent APIs.** If something does not compile after two attempts, stop and report what you tried.
- State lives in entities. Call `cx.notify()` only when something visible changed. Render only the visible lines.

## 4. Architecture

A cargo workspace with two crates. Keep it this simple until there is a real reason to split further.

```text
fasditor/
├── AGENTS.md
├── Cargo.toml              Workspace and release profile
├── crates/
│   ├── core/               Pure Rust, no GPUI, fully unit-tested
│   │                       text buffer, undo/redo, selections, search,
│   │                       line endings, indentation detection, language
│   │                       detection, file read/write, name validation
│   └── app/                GPUI application
│                           window, views, menus, commands, themes, settings
├── assets/                 fonts, themes/*.json, icons/*.svg
└── docs/                   DECISIONS.md, PERF.md, TESTING.md
```

Create folders and files only when needed.

- **One command registry.** Every user action is a command with an id, label, shortcut and enabled/checked state, defined in one place. Menus, keybindings, context menus and a future command palette are all generated from it. Never keep a second table of shortcuts.
- **One settings struct**, saved as a small file in the app data folder, loaded once at startup.
- **Themes are data**, never hard-coded colors in code (see section 8).
- Keep views small. A view draws and forwards events. Logic that can be tested without a window belongs in `core`.

## 5. Performance rules

- Draw only the visible lines. Never lay out or shape the whole file.
- Cache shaped text per visible line, and invalidate only the lines that changed.
- Parse and highlight incrementally. Small buffers (up to the measured
  `SYNC_PARSE_LIMIT`, see `docs/PERF.md`) may reparse synchronously before
  painting so typed characters never flash plain; larger buffers stay off
  the UI thread. Never block the UI thread on disk.
- Load fonts, grammars and optional features lazily, on first use.
- Closing a tab frees its buffer, syntax tree and undo history.
- Avoid cloning large strings or the whole buffer. Use the rope, slices, and `Arc` or shared strings in views.
- No allocations in per-frame hot paths where avoidable.
- Large files: ask before opening above 5 MB, refuse above 100 MB, with a clear message.
- **Measure, don't guess.** Use release builds only. Record baselines in `docs/PERF.md` (cold start to first frame, idle private memory with one small file and with ten files, idle CPU, exe size). Do not regress a recorded number by more than 10% without the owner's approval.

## 6. Code quality rules

- Small, focused functions and modules. No file over about 500 lines without a reason.
- Names say what things are. Comments explain why, not what.
- Errors: return `Result`, show a short human message to the user, and log the technical detail.
- No dead code, no commented-out code, no `TODO` without a matching entry in the roadmap.
- Do not refactor unrelated code or rename files in the middle of a feature task.
- Every new pure-logic function in `core` gets a unit test: buffer edits, line endings, indentation detection, name validation, path safety, language detection.
- Keep dependencies few. Before adding a crate, tell the owner: what it does, why `std` or existing code is not enough, its license, and its size impact. Record accepted crates in `docs/DECISIONS.md`.

## 7. Safety checks for file operations

- Validate names: not empty, no `/` `\` or `: * ? " < > |`, not `.` or `..`, and the final path must stay inside the target folder.
- Creating files uses create-new semantics so nothing is ever overwritten.
- Preserve the file's line endings (LF or CRLF) when saving. Do not silently convert.
- The live server serves files only: no dotfiles, no `..`, no symlink escapes, GET and HEAD only, and the Host header must be localhost.

## 8. Product spec carried over from the first version

Follow this without re-asking. Ask the owner only when something here conflicts with reality.

**Name:** Fasditor (capital F for display, lowercase `fasditor` for crates and the binary). App identifier: `com.tasinone.fasditor`.

### Layout (VS Code style title bar)

From top to bottom:

1. **Title bar,** one custom-drawn row (about 32 px). Left to right: the app icon, the menus **File, Edit, Find, View, Help**, an empty drag region (double-click toggles maximize), then the window buttons (minimize, maximize/restore, close). Menus, icons and window buttons are not part of the drag region.
2. **Workspace.** The sidebar (file tree) on the left, then one to three editor groups side by side. Each group has its own tab strip and editor.
3. **Prompt bar,** shown only when needed, full width, directly above the status bar. It is used for search and for every one-line input (see below).
4. **Status bar,** full window width, at the very bottom. The sidebar toggle is its first item. It is not in the title bar.

**Menus in the title bar:** click a menu to open it. While one is open, hovering another menu switches to it. Click outside or press Esc to close it. Set a minimum window width so the menus, icons and window buttons never overlap.

**Tab bar icons (live server, terminal, split):**
- They sit in their own fixed holder at the workspace's right edge, level with the tab bars (VS Code style), in that order. The workspace is two side-by-side holders: the groups area (tab bars + editors, which divides on split) and the icon holder (never divides, never follows the active group). The icons act on the active group/tab. A group with no tabs draws no tab bar; with nothing open anywhere, the icon holder is hidden too (owner ruling).
- Live server icon: starts the live server; while it runs it becomes a stop square. Terminal icon: opens the system terminal in the project folder.
- Split icon: Split Right (`Ctrl+\`). At most 3 groups. At 3 it is disabled with the tooltip "Maximum 3 columns".
- There are no tab-strip arrow buttons (owner ruling, DECISIONS 0017): the mouse wheel over a tab strip scrolls it.

**Three surfaces (Zed-style):**
- `chrome`: title bar (including its menus) and status bar
- `panel`: sidebar, tab strip, inactive tabs, prompt bar, menus, context menus, modals
- `editor`: code area, line-number gutter and the active tab (the active tab joins the editor)

**Fonts (bundled locally):** JetBrains Mono for code, 14 px, line height 1.4. Inter for the interface, 13 px — except menu titles/items, tab names and sidebar rows at 12 px, with menu titles in SemiBold weight; the active tab's label is Normal weight in the theme accent colour (owner ruling, DECISIONS 0019/0020). Whole-pixel line heights.

**Themes:** two built-in themes, "Fasditor Dark" (Catppuccin Mocha) and "Fasditor Light" (Catppuccin Latte), defined only in JSON files (`assets/themes/fasditor-dark.json`, `fasditor-light.json`). Keys:
- `ui`: chrome, panel, editor, border, text, textMuted, lineNumber, lineNumberActive, selection, activeLine, hover, selected, accent, cursor, searchMatch, searchMatchActive, error, warning, success
- `syntax`: comment, keyword, operator, string, number, constant, function, variable, property, type, tag, attribute, punctuation, meta, regexp, heading, link, emphasis, strong, quote, invalid

Colors are validated hex values (`#rgb`, `#rrggbb`, `#rrggbbaa`). Missing keys fall back to the built-in theme of the same type. Switching themes is instant. The first launch follows the OS setting, and `Ctrl+Shift+T` toggles between dark and light.

### Tabs and groups

- One tab per file, with an unsaved dot and drag-to-reorder inside its group.
- Opening a file that is already open activates its first tab, in whichever group it is. (Split copies, below, are the one way a file gets a second tab.)
- Split view has **at most 3 columns**. Split Right creates a group to the right of the active group, opening a **copy of the active tab** there (file or untitled; the source tab stays put). With no active tab the new group starts empty. Views of the same file share one live file model (text, undo history, save state) and keep independent caret/selection, scroll and folds: edits, undo and saves in one view update every view immediately (DECISIONS 0033). Closing the last tab of a group removes that group.
- `Ctrl+1`, `Ctrl+2`, `Ctrl+3` focus a group. `Ctrl+Tab` and `Ctrl+Shift+Tab` switch tabs.
- Every command (save, close, search, status bar, zoom) acts on the active group's active tab.

### Status bar

```text
[sidebar toggle] [Line 45, Column 26] [message area ......] [Live: 5500]        [LF] [Spaces: 2] [Plain Text] [play] [terminal]
```

Left side, in order:
1. **Sidebar toggle icon** (`Ctrl+B`). Shows or hides the sidebar and remembers the state.
2. **Line and column** (`Line 45, Column 26`). Click opens the "Go to Line" prompt bar.
3. **Message area** (flexible width). Shows short notices such as "Saved index.html" and errors. Keep only the latest message, no history. Notices clear after 3 seconds and errors after 6.
4. **Live server indicator** (`Live: 5500`). Visible only while the server runs. Click stops it.

Right side, in order:
1. **Line ending** (`LF` or `CRLF`). Click toggles it for the active tab and marks the tab as modified.
2. **Indentation** (`Spaces: 2` or `Tab Size: 4`). Display only.
3. **Language name** (`Plain Text`, `Rust`, ...). Display only.

(The live-server play/stop and terminal icons live at the right end of the tab bar, DECISIONS 0017; the `Live: <port>` indicator above stays in the status bar while the server runs.)

With no tab open, hide line and column, line ending, indentation and language. The sidebar toggle always stays.

### Prompt bar (one component, three modes)

One bottom bar, one at a time. Opening a different mode cancels the current one. Enter confirms or goes to the next match, Esc closes it and returns focus to the editor. No overlay.

- **Input mode** (single field): New File (label "File Name:"), New Folder ("Folder Name:"), Rename ("New Name:"), Go to Line ("Go to Line:"). Validation errors appear in the status bar message area instead of beside the field, and Enter does nothing while there is an error.
- **Find mode:** three toggles (**Aa** match case, **.\*** regular expression, **ab** whole word) and a match count (`3 of 12` or `No results`) on the left; a right-aligned block with the "Find:" label, a stretching text field, **Prev**/**Next** buttons and the close button in its own column at the right edge (owner layout, DECISIONS 0020). All matches are highlighted in the editor while the bar is open, and the current match is stronger. Typing updates the matches immediately. Enter goes to the next match, Shift+Enter to the previous. An invalid regex shows an error and keeps the old highlights. `Ctrl+F` opens with the last query from memory, never seeded from the editor selection (owner ruling, 2026-12-14). While the prompt is open, clicking in the editor hands keyboard focus to the editor (the prompt stays open; Esc closes it); clicking a prompt field places the caret by mouse.
- **Replace mode:** Find mode plus a second row in the same right-aligned block: "Replace:" label, a replace field the same width as the Find field (both fields start at the same x), and fixed-width **Replace** / **Replace All** buttons.
- The last query, toggles and replace text are remembered while the app runs and are shared by all tabs.

### Menu options

**File**
- **New File** (`Ctrl+N`): untitled tab, nothing written to disk
- **Open File…** (`Ctrl+O`): multi-select dialog; files that are already open activate their tab
- **Open Folder…** (`Ctrl+Shift+O`): sets the project and sidebar root
- **Close Folder** (`Ctrl+Shift+W`): clears the sidebar; tabs stay open
- **Save** (`Ctrl+S`)
- **Save As…** (`Ctrl+Shift+S`)
- **Save All** (`Ctrl+Alt+S`): untitled tabs ask for a path one by one
- **New Window** (`Ctrl+Shift+N`): starts another app instance
- **Close Window** (`Alt+F4`, display only): with the unsaved-changes check
- **Close File** (`Ctrl+W`): asks first if modified
- **Revert File:** reload from disk after confirmation; disabled for untitled tabs
- **Close All Files** (`Ctrl+Alt+W`)
- **Exit** (`Ctrl+Q`): quits with the same unsaved-changes check

**Edit**
- **Undo** (`Ctrl+Z`), **Redo** (`Ctrl+Y`)
- **Cut** (`Ctrl+X`), **Copy** (`Ctrl+C`), **Paste** (`Ctrl+V`): use the system clipboard, from the menu and from the keyboard
- **Select All** (`Ctrl+A`)

**Find**
- **Find** (`Ctrl+F`): opens the prompt bar in Find mode
- **Find Next** (`F3`), **Find Previous** (`Shift+F3`)
- **Replace** (`Ctrl+H`): opens Replace mode with the replace field focused
- **Replace Next** (`Ctrl+Shift+1`), **Replace All** (`Ctrl+Alt+Enter`)
- **Match Case** (`Alt+C`), **Regular Expression** (`Alt+R`), **Whole Word** (`Alt+W`)
- **Go to Line…** (`Ctrl+G`): prompt bar input mode; accepts `line` or `line:column`

**View**
- **Appearance** (submenu)
  - Built-in **Fasditor Dark** and **Fasditor Light** (radio items)
  - User themes from the themes folder, sorted by name, duplicates shown as `Name (2)` (radio items). Later milestone.
  - Separator, then **Open Themes Folder** (later milestone)
- **Word Wrap** (`Alt+Z`, checkbox, remembered)
- **Zoom In** (`Ctrl+=`), **Zoom Out** (`Ctrl+-`), **Reset Zoom** (`Ctrl+0`): code area only, 8 to 40 px
- **Terminal** (``Ctrl+` ``): opens the system terminal

**Help**
- **View License:** opens `https://github.com/tasinone/Fasditor/blob/main/LICENSE`
- **About:** a small modal with the app name and version

### Sidebar and file tree

- The header shows **EXPLORER**, or the name of the opened folder. With a folder open, three icon buttons sit on the right:
  - **New File:** prompt bar, creates an empty file in the target folder, then opens it
  - **New Folder:** prompt bar, creates the folder in the target folder
  - **Collapse Folders:** collapses all expanded folders
- With no folder open, the sidebar shows **NO FOLDER OPENED**.
- Tree behavior:
  - Lazy loading: one level at a time. Subfolders load on first click and are cached.
  - Folders first, then files, alphabetical.
  - Click a folder to toggle it. Click a file to open it or activate its tab.
  - The selected row is highlighted. **Target folder** for new items is the selected folder, the parent of the selected file, or the project root.
- A draggable divider resizes the sidebar. Limits are 160 px up to 600 px or 50% of the window, whichever is smaller. Double-click resets it to 240 px. The width is remembered. The divider takes no layout space.
- New files are created with create-new semantics and never overwrite an existing file.
- When the project folder is inside a git repo, file rows show a subtle `M` (modified, warning colour) or `U` (untracked, success colour) badge; dirty folders show a small coloured dot in the same colours. Git status is lazy and event-driven only: checked once on folder open and refreshed off the UI thread after saves and sidebar file operations. Never poll, watch or run git while idle or on a non-repo folder.
- External filesystem changes (create, delete, rename, paste outside the editor) refresh the root and every loaded expanded tree level off the UI thread on window activation, sidebar hover entry, or showing the sidebar; no file watcher or polling loop runs. Git status is also rechecked on those events for an already-confirmed repo.

**Context menu on a file row**
- **Rename…:** prompt bar prefilled with the full name, with only the part before the extension selected; the name is validated
- **Delete File:** asks first, then moves to the recycle bin (never a permanent delete)
- **Open Containing Folder…:** reveals the file in the OS file manager, selected
- **Copy Path:** absolute path to the clipboard

**Context menu on a folder row**
- **New File…:** in this folder, same prompt bar flow
- **Rename…:** prompt bar with the whole folder name selected
- **Open Folder…:** reveals the folder in the OS file manager
- **Copy Path**
- separator
- **New Folder…:** prompt bar, label "Folder Name:"
- **Delete Folder:** asks first, then moves to the recycle bin
- **Find in Folder…:** disabled for now

**Side effects of rename and delete:**
- Open tabs under a renamed path get the new path and name, and their language is detected again.
- Tabs under a deleted path close with the file (owner ruling, 2026-12-14; the delete confirmation warns when unsaved changes would be lost). This is the one deliberate exception to "never lose user data": the owner asked for VS Code/Sublime behaviour here.
- Remembered "expanded folder" state is remapped when a folder is renamed.

### Editor behavior

- Tab and Shift+Tab indent and unindent. The indentation style (2, 3, 4 or 8 spaces, or tabs) is detected per file when it opens.
- Line numbers have a fixed minimum width (two digits) so the gutter does not jump at 10 lines, and the active line number is highlighted.
- Code folding, with arrows that appear only on gutter hover.
- Zoom changes only the code area.
- Thin (6 px) auto-hide scrollbars: vertical on the sidebar and editor, horizontal on the editor (wrap off). They appear while scrolling or hovered, hide about a second after, and the thumbs can be dragged (DECISIONS 0021).

### Files

- Only **UTF-8 text** files open. Anything else shows one message: `Can't open <file>. Only UTF-8 text files are supported.`
- A UTF-8 BOM is kept when the file is saved. Line endings (LF or CRLF) are preserved on save.

### Terminal and live server

- **Terminal** (status bar icon and View menu): opens the system terminal in the project folder. If none is open, the active file's folder, else the home folder.
- **Live server** (play icon): starts only on demand and stops completely when stopped (no thread, no socket, no timer). Serves the project folder on `127.0.0.1`. There is no file watcher: saving a file inside the editor triggers a reload. Stop it on app exit.

## 9. Out of scope for now

Do not build these unless the owner asks: language servers (LSP), a plugin or extension system, git integration beyond the lazy sidebar `M`/`U` status badges, AI features, an embedded terminal, non-UTF-8 encodings, minimap, diff view, find in files, debugger, auto-update, telemetry.

## 10. Roadmap and milestones

Work in order and stop after each milestone for review.

- **M0, prove it:** one window that opens a file, scrolls it smoothly, and lets you type, select and undo. Record all numbers in `docs/PERF.md`. The owner decides whether to continue based on them.
- **M1, editor core:** rope buffer, selections, undo/redo, clipboard, line endings, indentation, save and open.
- **M1b, syntax highlighting:** load the real theme JSON (replacing theme_tmp.rs), then tree-sitter with incremental parsing on a background thread and highlights for the visible lines only. Colors come from the theme's `syntax` keys. Start with JSON, JavaScript, Python, HTML, CSS and Markdown behind cargo features, adding one language at a time and recording the size cost. Skip highlighting for files over a size limit.
- **M2, workspace:** file tree, tabs, open folder, prompt bar, right-click menu, file operations.
- **M3, look and feel:** title bar with menus, tab arrows and split icon, themes, fonts, status bar, search in the prompt bar, zoom, folding.
- **M4, more:** split view, terminal button, live server.
- **Later:** user-installable themes (a folder of JSON files), then the out-of-scope list if wanted.

## 11. Commands

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo run                 # development
cargo build --release     # for all measurements
```

Release profile starting point (measure `opt-level = "s"` against `3` and record the result in `docs/PERF.md`):

```toml
[profile.release]
codegen-units = 1
lto = true
panic = "abort"
strip = true
```

## 12. How to work

1. **Plan in 3 lines** before changing code. For a bug, find and state the root cause first, then fix it. Do not patch symptoms or hide races with sleeps.
2. **Small diffs.** One task, one change set. Do not touch files unrelated to the task.
3. **Ask before:** adding a dependency, changing the pinned GPUI version, changing the architecture, deleting files, or changing the license.
4. **Stop after two failed attempts** at the same problem and report what you tried, instead of looping.
5. **Verify.** Run format, clippy and tests, and run the app when the change is visible. Say what you tested and what you could not.
6. **Report briefly** at the end: files changed, what you verified, anything left undone, and any measurement taken.
7. Keep `README.md`, `docs/DECISIONS.md` and `THIRD_PARTY_LICENSES.md` up to date when behavior, dependencies or decisions change.
8. **Missing assets are a blocker.** Fonts, theme files, icons and any other required asset must be tracked in git. If one is missing or fails to load, stop and tell the owner. Never fall back silently to a different font, color or file.

## 13. Definition of done

- Builds with no warnings. `fmt`, `clippy` and `test` pass.
- Works on Windows and Linux (or the Linux gap is stated).
- Works in both themes and at different zoom levels.
- Idle CPU stays at about 0%, and no PERF baseline regressed.
- No new dependency or file was added without approval.
- The owner can understand the change from the diff and the short report.