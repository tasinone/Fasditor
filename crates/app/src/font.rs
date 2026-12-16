//! Embedded fonts: JetBrains Mono (Regular/Bold/Italic/BoldItalic) for
//! code and Inter for the UI (Regular/Medium/SemiBold/Bold).
//! Registration happens once at startup; the editor advance is derived here.
//!
//! Deliberately NOT bundled: the Inter italic faces and
//! SymbolsNerdFontMono. Nothing in the app requests them (the UI never
//! sets italic; icons are SVGs), and every bundled byte must earn its
//! place (owner priority 3, small binary). Bundle a face only when a
//! feature actually requests it — the owner's full font folder
//! (outside this repo) is the source if that ever happens
//! (DECISIONS 0021, eleventh follow-up).

use std::borrow::Cow;

use gpui::{App, SharedString, font, px};

use crate::editor::FONT_SIZE;

/// Family name exactly as written inside the font file (`name` table, nameID 1).
pub const FAMILY: &str = "JetBrains Mono";

/// Embedded JetBrains Mono faces. Tracked in git; see AGENTS.md section
/// 12.8. All four faces share the same monospace advance, so syntax
/// bold/italic runs stay on the measured grid instead of falling back
/// to a substituted proportional font (which widened lines past the
/// horizontal scroll maximum — DECISIONS 0021, eleventh follow-up).
const JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
const JETBRAINS_MONO_BOLD: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf");
const JETBRAINS_MONO_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono-Italic.ttf");
const JETBRAINS_MONO_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono-BoldItalic.ttf");

/// UI family name exactly as written inside the Inter font files.
pub const UI_FAMILY: &str = "Inter";

/// Embedded Inter weights (SIL OFL 1.1, see `assets/fonts/Inter-OFL.txt`).
const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-Bold.ttf");

/// Resolved font facts plus any load failure.
pub struct EditorFont {
    pub family: SharedString,
    /// Advance width of one monospace character at `FONT_SIZE`.
    pub advance: f32,
    /// Human-readable reason the font could not be used, if any.
    pub error: Option<String>,
}

impl EditorFont {
    /// A safe placeholder used only to keep the type total when loading fails; the
    /// window surfaces `error` instead of silently drawing with another font.
    fn failed(message: String) -> Self {
        eprintln!("warning: editor font unavailable: {message}");
        Self {
            family: FAMILY.into(),
            advance: FONT_SIZE * 0.6,
            error: Some(message),
        }
    }
}

/// Register the embedded font and measure its advance. Called once at startup.
pub fn load(cx: &App) -> EditorFont {
    if let Err(error) = cx.text_system().add_fonts(vec![
        Cow::Borrowed(JETBRAINS_MONO_REGULAR),
        Cow::Borrowed(JETBRAINS_MONO_BOLD),
        Cow::Borrowed(JETBRAINS_MONO_ITALIC),
        Cow::Borrowed(JETBRAINS_MONO_BOLD_ITALIC),
        Cow::Borrowed(INTER_REGULAR),
        Cow::Borrowed(INTER_MEDIUM),
        Cow::Borrowed(INTER_SEMIBOLD),
        Cow::Borrowed(INTER_BOLD),
    ]) {
        return EditorFont::failed(format!("could not register embedded fonts: {error}"));
    }

    let (i_width, w_width) = match measure(cx, FAMILY) {
        Some(widths) => widths,
        None => return EditorFont::failed("could not shape test glyphs".to_string()),
    };

    #[cfg(debug_assertions)]
    {
        println!("editor font family: {FAMILY}");
        println!("advance of 'i': {i_width:.3} px, advance of 'W': {w_width:.3} px");
    }

    // A monospace font must advance 'i' and 'W' identically. If they differ we are
    // looking at a fallback proportional face, which is exactly the silent-substitution
    // failure AGENTS.md forbids.
    if (i_width - w_width).abs() > 0.01 || i_width <= 0.0 {
        return EditorFont::failed(format!(
            "'{FAMILY}' is not monospace after loading (i={i_width:.3}, W={w_width:.3}); refusing to substitute"
        ));
    }

    EditorFont {
        family: FAMILY.into(),
        advance: w_width,
        error: None,
    }
}

/// Advance width of one monospace character at an arbitrary size
/// (used to re-measure when the user zooms).
pub fn advance_at(cx: &App, family: &str, size: f32) -> Option<f32> {
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&font(family.to_string()));
    let w = text_system.advance(font_id, px(size), 'W').ok()?;
    Some(f32::from(w.width))
}

/// Advance widths of `i` and `W` in the given family at `FONT_SIZE`.
///
/// Measured through the text system's glyph metrics rather than by shaping a line,
/// because `App::text_system` exposes `advance` but not line shaping (that lives on
/// the per-window text system).
fn measure(cx: &App, family: &str) -> Option<(f32, f32)> {
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&font(family.to_string()));
    let i = text_system.advance(font_id, px(FONT_SIZE), 'i').ok()?;
    let w = text_system.advance(font_id, px(FONT_SIZE), 'W').ok()?;
    Some((f32::from(i.width), f32::from(w.width)))
}
