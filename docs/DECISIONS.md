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

`fasditor-app` does not yet depend on `fasditor-core`; the dependency is added
when the first shared type exists, to avoid an unused-dependency warning.
