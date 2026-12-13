//! Loading the built-in themes from their JSON assets.
//!
//! Parsing and validation live in `fasditor-core`; this module embeds the files
//! and converts core colors to GPUI colors. A built-in theme that fails to load
//! is fatal (AGENTS.md section 12.8): `main` reports it and exits instead of
//! silently substituting other colors. The shipped files are also parsed by
//! core unit tests, so a corrupt asset fails the test suite first.

use std::sync::Arc;

use fasditor_core::{Color, Theme, parse_theme};
use gpui::Rgba;

const DARK_JSON: &str = include_str!("../../../assets/themes/fasditor-dark.json");
const LIGHT_JSON: &str = include_str!("../../../assets/themes/fasditor-light.json");

/// Load and validate the built-in dark theme.
pub fn load_dark() -> Result<Arc<Theme>, String> {
    parse_theme(DARK_JSON)
        .map(Arc::new)
        .map_err(|error| format!("built-in dark theme is invalid: {error}"))
}

/// Load and validate the built-in light theme.
pub fn load_light() -> Result<Arc<Theme>, String> {
    parse_theme(LIGHT_JSON)
        .map(Arc::new)
        .map_err(|error| format!("built-in light theme is invalid: {error}"))
}

/// Convert a core color to GPUI's float RGBA.
pub fn to_rgba(color: Color) -> Rgba {
    Rgba {
        r: color.r as f32 / 255.0,
        g: color.g as f32 / 255.0,
        b: color.b as f32 / 255.0,
        a: color.a as f32 / 255.0,
    }
}
