<div align="center">

# Fasditor

**A small, fast, no-nonsense code editor.**
Written in Rust with GPUI — no WebView, no Electron, no Tauri.

![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-blue)
![Rust](https://img.shields.io/badge/Rust-stable-000000?logo=rust&logoColor=white)

</div>

---

## Features

- Fast startup, low memory, and no background work while idle — no timers, watchers or telemetry.
- Rope-based text buffer with undo/redo, multiple selections, word wrap and indentation-based code folding.
- Sidebar file-type icons for the supported languages, media, fonts, config and dotfiles, readme/license files and unknown or unsupported files.
- Indentation guides drawn in the visible rows, following the file's detected space or tab indentation.
- Syntax highlighting for HTML, CSS, JavaScript, TypeScript/TSX, Python, XML, PHP, JSON and Markdown (tree-sitter, each behind a cargo feature).
- File explorer sidebar with lazy tree loading, create/rename, and recycle-bin deletes (never permanent).
- Tabs with unsaved-change protection, and split view with up to 3 editor groups (`Ctrl+\`, draggable dividers).
- Find & replace prompt bar with match case / whole word toggles, and Go to Line (`line:column` works too).
- Zoom the code area only (`Ctrl+=` / `Ctrl+-` / `Ctrl+0`, or `Ctrl` + mouse wheel), 8–40 px.
- Two built-in themes (Catppuccin Mocha/Latte) plus your own JSON themes — see [Themes](#themes).
- Live server: press play at the right end of the tab bar and your project is served on `http://127.0.0.1:5500` (localhost only, GET/HEAD only). Saving inside the editor reloads open pages automatically; folders without an `index.html` show a listing.
- Terminal button opens a new system terminal window in the project folder.
- UTF-8 files only, with BOM and LF/CRLF line endings preserved on save.

## Getting started

### Prerequisites

- [Rust](https://rustup.rs) (stable, via rustup)
- **Windows:** the Microsoft C++ Build Tools ("Desktop development with C++" workload)
- **Linux:** the system libraries GPUI needs on your distribution

### Run in development mode

```bash
git clone https://github.com/tasinone/Fasditor.git
cd Fasditor
cargo run
```

The first build takes a few minutes; later runs are faster.

### Build a release version

```bash
cargo build --release
```

Use the release build for real work and for any speed/memory measurement — debug builds are slower and larger.

## Useful commands

| Command | What it does |
|---|---|
| `cargo run` | Runs the app in development mode |
| `cargo build --release` | Builds the release executable |
| `cargo test` | Runs the unit tests (buffer, search, settings, themes…) |
| `cargo clippy --all-targets -- -D warnings` | Lints everything; warnings are errors |
| `cargo fmt` | Formats the code |

## Keyboard shortcuts

### File

| Action | Shortcut |
|---|---|
| New File | `Ctrl+N` |
| Open File… | `Ctrl+O` |
| Open Folder… | `Ctrl+Shift+O` |
| Close Folder | `Ctrl+Shift+W` |
| Save | `Ctrl+S` |
| Save As… | `Ctrl+Shift+S` |
| Save All | `Ctrl+Alt+S` |
| New Window | `Ctrl+Shift+N` |
| Close Window | `Alt+F4` |
| Close File | `Ctrl+W` |
| Close All Files | `Ctrl+Alt+W` |
| Exit | `Ctrl+Q` |

### Edit

| Action | Shortcut |
|---|---|
| Undo | `Ctrl+Z` |
| Redo | `Ctrl+Y` |
| Cut | `Ctrl+X` |
| Copy | `Ctrl+C` |
| Paste | `Ctrl+V` |
| Select All | `Ctrl+A` |

### Find

| Action | Shortcut |
|---|---|
| Find | `Ctrl+F` |
| Find Next | `F3` |
| Find Previous | `Shift+F3` |
| Replace | `Ctrl+H` |
| Replace Next | `Ctrl+Shift+1` |
| Replace All | `Ctrl+Alt+Enter` |
| Match Case | `Alt+C` |
| Regular Expression | `Alt+R` |
| Whole Word | `Alt+W` |
| Go to Line… | `Ctrl+G` |

### View

| Action | Shortcut |
|---|---|
| Word Wrap | `Alt+Z` |
| Zoom In | `Ctrl+=` |
| Zoom Out | `Ctrl+-` |
| Reset Zoom | `Ctrl+0` |
| Terminal | ``Ctrl+` `` |
| Toggle Sidebar | `Ctrl+B` |
| Toggle Theme (dark/light) | `Ctrl+Shift+T` |
| Split Right | `Ctrl+\` |
| Focus Group 1 / 2 / 3 | `Ctrl+1` / `Ctrl+2` / `Ctrl+3` |
| Next / Previous Tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Rename Selected (in sidebar) | `F2` |

### While editing

- `Tab` / `Shift+Tab` indent and unindent the selection.
- `Backspace` inside leading indentation removes one indent level: spaces snap back to the previous indent-width column and tabs delete one tab.
- Arrow keys, `Home`/`End`, `PageUp`/`PageDown` move by line and screenful (visual rows when wrapped).
- `Ctrl` + mouse wheel over the code zooms; `Shift` + wheel scrolls horizontally.
- `Esc` closes the prompt bar, menus and dialogs.

> Note: regular-expression search is reserved in the UI but not implemented yet — the find bar reports it as unsupported.

## Themes

Themes are plain JSON data — colors are never hard-coded in the app. The built-in **Fasditor Dark** (Catppuccin Mocha) and **Fasditor Light** (Catppuccin Latte) live in `assets/themes/`.

**Your own themes:** open **View → Theme → Open Themes Folder**, drop JSON files there, and they appear in the same menu (sorted by name; duplicates show as `Name (2)`). The folder is:

- Windows: `%APPDATA%\Fasditor\themes`
- Linux: `~/.config/fasditor/themes`

Each file needs a `name` and a `type` (`dark` or `light`), a `ui` section (interface colors) and a `syntax` section (token colors). The easiest starting point is to copy a built-in file from `assets/themes/` and change the colors. Keys you omit fall back to the built-in theme of the same type; invalid files are ignored. Your choice is remembered between launches, and `Ctrl+Shift+T` always returns to a built-in theme. Files are re-read when you open the Theme menu, so edits while the app runs apply on the next open.

Switching themes is instant. On first launch the app follows your OS appearance.

## Project structure

```text
crates/
  core/   Pure Rust, no UI: text buffer, undo/redo, search, file IO, theme parsing, settings
  app/    GPUI application: window, editor view, menus/commands, live server
assets/   Fonts, themes/*.json, icons/*.svg
docs/     DECISIONS.md (why things are the way they are), PERF.md (measurements)
```

One command registry (`crates/app/src/commands.rs`) drives menus, shortcuts and context menus. One settings file (`settings.json` in the app-data folder) holds your preferences.

## Notes and limits

- Only UTF-8 text files open; anything else shows a short message instead of garbled text.
- The live server binds `127.0.0.1` only, serves files only (no dotfiles, no escaping the project folder), and stops completely when you press stop — no thread, socket or timer remains.
- Linux uses the platform window decorations; the custom title bar (menus) is a Windows/macOS layout.

See [LICENSE](LICENSE) for license terms.
