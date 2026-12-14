# Testing

Two layers, by design (owner ruling): automated gates catch what nobody can
see; the owner hand-tests everything visible and reports back.

## Automated gates (run by the agent)

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
cargo test
cargo build --release   # measure exe size after dependency/grammar changes
```

All must pass with zero warnings before a change is handed over. Unit tests
live in the code they cover (`core` is fully unit-tested pure logic; the app
crate tests highlighting, themes, live-server safety and settings IO).

Baselines that must not regress >10% without owner approval: `docs/PERF.md`.

## Manual checklist (owner, visible behaviour)

Run the release or debug build and check the area you changed. The standing
checks after any editor-core change:

- [ ] Type, select, undo/redo, save, reopen — nothing lost or shifted.
- [ ] Both themes (Ctrl+Shift+T), at two zoom levels.
- [ ] CRLF file saves as CRLF; BOM file keeps its BOM.
- [ ] Unsaved tab prompts before close (tab ×, window close, Exit).
- [ ] Sidebar: create/rename/delete (recycle bin), context menus.
- [ ] Prompt bar: find/replace navigation, Esc, click-to-place caret,
      editor mouse usable while open.
- [ ] Split view (Ctrl+\), Ctrl+1/2/3, divider drag, relaunch restores
      tabs, folder, split widths and window position.
- [ ] Live server: play/stop, browser reload on save, stops on exit.
- [ ] Idle: Task Manager CPU ~0% and memory in the PERF.md budget.

## Known gaps

- Linux is untested (no Linux box yet): packaging, title bar fallbacks and
  terminal spawn are unverified there.
- Very large files (20 MB+) and minified single-line files are only lightly
  exercised; see DECISIONS 0014.
