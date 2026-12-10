//! TEMP: a handful of colors copied by hand from the "ui" section of
//! assets/themes/fasditor-dark.json (recovered from git history, since the asset
//! folder does not exist yet in this Milestone).
//!
//! These constants are a placeholder for M0 step 2 only. M3 replaces this file with
//! real theme loading from JSON; nothing else should read it.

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
