//! TEMP colors copied by hand from the "ui" section of
//! assets/themes/fasditor-dark.json (recovered from git history, since the asset
//! folder does not exist yet).
//!
//! M3 replaces this file with real theme loading from JSON; nothing else reads it.

use gpui::Rgba;

/// Editor background (`ui.editor` #141820).
pub const EDITOR: Rgba = Rgba {
    r: 0x14 as f32 / 255.0,
    g: 0x18 as f32 / 255.0,
    b: 0x20 as f32 / 255.0,
    a: 1.0,
};

/// Primary text (`ui.text` #e2e7f0).
pub const TEXT: Rgba = Rgba {
    r: 0xe2 as f32 / 255.0,
    g: 0xe7 as f32 / 255.0,
    b: 0xf0 as f32 / 255.0,
    a: 1.0,
};

/// Gutter line numbers (`ui.lineNumber` #4a5366).
pub const LINE_NUMBER: Rgba = Rgba {
    r: 0x4a as f32 / 255.0,
    g: 0x53 as f32 / 255.0,
    b: 0x66 as f32 / 255.0,
    a: 1.0,
};

/// Muted text for hints and error messages (`ui.textMuted` #8b95a8).
pub const TEXT_MUTED: Rgba = Rgba {
    r: 0x8b as f32 / 255.0,
    g: 0x95 as f32 / 255.0,
    b: 0xa8 as f32 / 255.0,
    a: 1.0,
};

/// Caret bar (`ui.cursor` #ffb86c).
pub const CURSOR: Rgba = Rgba {
    r: 0xff as f32 / 255.0,
    g: 0xb8 as f32 / 255.0,
    b: 0x6c as f32 / 255.0,
    a: 1.0,
};

/// Selected text background (`ui.selection` #4f73a845).
pub const SELECTION: Rgba = Rgba {
    r: 0x4f as f32 / 255.0,
    g: 0x73 as f32 / 255.0,
    b: 0xa8 as f32 / 255.0,
    a: 0x45 as f32 / 255.0,
};

/// Current-line highlight (`ui.activeLine` #1e243080).
pub const ACTIVE_LINE: Rgba = Rgba {
    r: 0x1e as f32 / 255.0,
    g: 0x24 as f32 / 255.0,
    b: 0x30 as f32 / 255.0,
    a: 0x80 as f32 / 255.0,
};

/// Current line number (`ui.lineNumberActive` #f0a35e).
pub const LINE_NUMBER_ACTIVE: Rgba = Rgba {
    r: 0xf0 as f32 / 255.0,
    g: 0xa3 as f32 / 255.0,
    b: 0x5e as f32 / 255.0,
    a: 1.0,
};
