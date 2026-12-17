# Third-party licenses

Fasditor itself is GPL-3.0-only licensed (see `LICENSE`). The third-party components below
are used under their own licenses. Full license texts live beside the assets or in
the crate sources.

## Fonts

### JetBrains Mono

- Files: `assets/fonts/JetBrainsMono-Regular.ttf`, `JetBrainsMono-Bold.ttf`,
  `JetBrainsMono-Italic.ttf`, `JetBrainsMono-BoldItalic.ttf`, `assets/fonts/OFL.txt`
- Version: 2.304 (static faces)
- Copyright 2020 The JetBrains Mono Project Authors
  (https://github.com/JetBrains/JetBrainsMono)
- License: SIL Open Font License, Version 1.1. Full text in
  `assets/fonts/OFL.txt`. The font is embedded in the binary and may be used,
  studied, modified and redistributed under the terms of that license; it may not
  be sold on its own, and modified versions may not use the reserved font name.

### Inter

- Files: `assets/fonts/Inter-Regular.ttf`, `Inter-Medium.ttf`,
  `Inter-SemiBold.ttf`, `Inter-Bold.ttf`, `assets/fonts/Inter-OFL.txt`
- Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter)
- License: SIL Open Font License, Version 1.1. Full text in
  `assets/fonts/Inter-OFL.txt`. The fonts are embedded in the binary and used
  for the interface text; the editor surface keeps JetBrains Mono.

## Icons

### Lucide

- Files: `assets/icons/*.svg` (`chevron-right`, `chevron-down`,
  `collapse-all`, `file-plus`, `folder-plus`, `maximize`, `minus`,
  `panel-left`, `play`, `restore`, `split`, `stop`, `terminal`, `x`,
  `file-exclamation`, `file-text`, `triangle-exclamation`, `letter-m`, `letter-u`)
- From Lucide (https://lucide.dev)
- License: ISC. Lucide icons are embedded in the binary as SVG assets.

### Material Icon Theme

- Files: `assets/icons/*.svg` (`audio`, `config`, `css`, `font`, `git`,
  `html`, `image`, `javascript`, `json`, `key`, `php`, `python`,
  `readme`, `typescript`, `video`, `xml`)
- Based on Material Icon Theme by Philipp Kief
  (https://github.com/PKief/vscode-material-icon-theme), from the 3.6.0
  enhanced fork (https://github.com/somq/pkief.material-icon-theme-3.6.0-enhanced)
- License: MIT. Icons are embedded in the binary as SVG assets.

### Bootstrap Icons

- Files: `assets/icons/markdown.svg`
- From Bootstrap Icons (https://icons.getbootstrap.com)
- License: MIT. Embedded in the binary as an SVG asset.

## Libraries

### GPUI (`gpui` 0.3.0) and `gpui_platform` 0.3.0

- Copyright 2022 Zed Industries, Inc.
- License: Apache License, Version 2.0. License text ships with the crates
  (`LICENSE-APACHE`).

### ropey 1.6.1

- Copyright 2017 Fredrik Nordström
- License: MIT OR Apache-2.0.

### serde_json 1.0.157 (with itoa, ryu and memchr)

- Copyright David Tolnay (serde_json, itoa, ryu); Andrew Gallant (memchr).
- Licenses: serde_json and itoa — MIT OR Apache-2.0; ryu — Apache-2.0 OR
  BSL-1.0; memchr — Unlicense OR MIT. License texts ship with the crates.

### trash 5.4.0 (with jiff, log, scopeguard, urlencoding and the windows crates)

- Copyright: the trash crate contributors (https://github.com/ArturKovacs/trash).
- License: MIT. License text ships with the crate. Used only to move deleted
  files and folders to the Recycle Bin / freedesktop trash, never to erase
  them permanently.

### winresource 0.1.34 (build-time only, Windows)

- Copyright: winresource contributors (https://github.com/BenjaminRi/winresource).
- License: MIT. Used only at build time to embed `assets/icon.ico` into the
  Windows executable; no winresource code ships in the binary.

### tiny_http 0.12.0

- Copyright: tiny_http contributors (https://github.com/tomaka/tiny-http).
- License: MIT OR Apache-2.0. Powers the live server (`127.0.0.1` only,
  started on demand). Its transitive dependencies are `ascii`,
  `chunked_transfer`, `httpdate` and `log`, all MIT/Apache-2.0.

### Rust standard library and crates.io dependencies

All other dependencies are pulled from crates.io under their own licenses; run
`cargo tree` for the full list.
