<div align="center">

# Fasditor

**A small, fast, no-nonsense code editor.**
Built with Tauri and CodeMirror 6, no heavy frameworks.

![Status](https://img.shields.io/badge/status-MVP-orange)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-blue)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)
![CodeMirror](https://img.shields.io/badge/CodeMirror-6-D30707)
![TypeScript](https://img.shields.io/badge/TypeScript-3178C6?logo=typescript&logoColor=white)
![Vite](https://img.shields.io/badge/Vite-646CFF?logo=vite&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white)

</div>

---

## Getting started

### 1. Prerequisites

- [Node.js](https://nodejs.org) (the LTS version) and npm
- [Rust](https://rustup.rs) (install with rustup and keep the defaults)
- The system libraries Tauri needs:
  - **Windows:** Microsoft C++ Build Tools (the "Desktop development with C++" workload) and WebView2 (already included on up-to-date Windows 10 and 11)
  - **Linux:** WebKitGTK and a few development packages, which differ by distribution

The full, current list for your system is in the [Tauri prerequisites guide](https://v2.tauri.app/start/prerequisites/).

Check that everything is installed:

```bash
node -v
npm -v
rustc --version
cargo --version
```

### 2. Get the code

```bash
git clone https://github.com/<your-username>/fasditor.git
cd fasditor
```

### 3. Install dependencies

```bash
npm install
```

### 4. Run in development mode

```bash
npm run tauri dev
```

The first run compiles the Rust code and takes a few minutes. Later runs are much faster. When the Fasditor window opens, you are ready to work. Changes to the frontend code update the window automatically, and changes to the Rust code restart the app.

### 5. Build a release version

```bash
npm run tauri build
```

The finished app and its installer are created in `src-tauri/target/release/` (installers are in the `bundle` folder inside it).

> **Tip:** Measure speed and memory use with the release build, not with `npm run tauri dev`. Development mode is slower and uses more memory.

## Useful commands

| Command | What it does |
|---|---|
| `npm install` | Installs the JavaScript dependencies |
| `npm run tauri dev` | Runs the app in development mode |
| `npm run tauri build` | Builds the release app and installer |
| `npm run dev` | Runs only the Vite web server (no desktop window) |
| `npm run build` | Type-checks and builds the frontend only |

## Keyboard shortcuts

| Action | Shortcut |
|---|---|
| New file | `Ctrl+N` |
| Open file | `Ctrl+O` |
| Open folder | `Ctrl+Shift+O` |
| Close folder | `Ctrl+Shift+W` |
| Save | `Ctrl+S` |
| Save as | `Ctrl+Shift+S` |
| Close tab | `Ctrl+W` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Toggle sidebar | `Ctrl+B` |
| Toggle theme | `Ctrl+Shift+T` |
| Find | `Ctrl+F` |
| Replace | `Ctrl+H` |
| Find next / previous | `F3` / `Shift+F3` |
| Select next occurrence | `Ctrl+D` |
| Indent / unindent | `Tab` / `Shift+Tab` |
| Zoom in / out / reset | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |

## Themes

Themes are plain JSON files in `src/themes/`. Each file has a `name`, a `type` (`dark` or `light`), a `ui` section for the interface colors and a `syntax` section for code colors. The built-in themes are based on the [Catppuccin](https://catppuccin.com) Mocha and Latte palettes.

To change a color, edit the value in the theme file. All colors are defined only in those files.

