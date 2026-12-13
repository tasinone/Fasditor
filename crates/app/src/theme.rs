//! Loading the built-in themes from their JSON assets.
//!
//! Parsing and validation live in `fasditor-core`; this module embeds the files
//! and converts core colors to GPUI colors. A built-in theme that fails to load
//! is fatal (AGENTS.md section 12.8): `main` reports it and exits instead of
//! silently substituting other colors. The shipped files are also parsed by
//! core unit tests, so a corrupt asset fails the test suite first.

use std::sync::Arc;

use fasditor_core::{Color, Theme, parse_theme, parse_user_theme};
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

/// One user theme loaded from the themes folder.
pub struct UserTheme {
    /// File name inside the folder; the identity persisted in settings.
    pub file_name: String,
    /// Menu label: the theme name, with ` (2)`, ` (3)`… for duplicates.
    pub label: String,
    pub theme: Arc<Theme>,
}

/// Load every valid `*.json` theme in `dir`, sorted by theme name then
/// file name. Invalid files are logged and skipped — a user theme must
/// never keep the app from starting. The folder is created when missing
/// so "Open Themes Folder" always has somewhere to go.
pub fn load_user_themes(dir: &std::path::Path, dark: &Theme, light: &Theme) -> Vec<UserTheme> {
    let _ = std::fs::create_dir_all(dir);
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut file_names: Vec<String> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.to_ascii_lowercase().ends_with(".json").then_some(name)
        })
        .collect();
    file_names.sort();
    let mut themes: Vec<UserTheme> = Vec::new();
    for file_name in file_names {
        match std::fs::read_to_string(dir.join(&file_name)) {
            Ok(text) => match parse_user_theme(&text, dark, light) {
                Ok(theme) => themes.push(UserTheme {
                    label: theme.name.clone(),
                    file_name,
                    theme: Arc::new(theme),
                }),
                Err(error) => eprintln!("Fasditor: ignoring invalid theme {file_name}: {error}"),
            },
            Err(error) => eprintln!("Fasditor: could not read theme {file_name} ({error})"),
        }
    }
    themes.sort_by(|a, b| {
        a.theme
            .name
            .to_ascii_lowercase()
            .cmp(&b.theme.name.to_ascii_lowercase())
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    let mut seen: Vec<String> = Vec::new();
    for theme in &mut themes {
        let duplicates = seen
            .iter()
            .filter(|name| name.as_str() == theme.theme.name.as_str())
            .count();
        seen.push(theme.theme.name.clone());
        if duplicates > 0 {
            theme.label = format!("{} ({})", theme.theme.name, duplicates + 1);
        }
    }
    themes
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_valid_themes_sorted_with_duplicate_labels() {
        let dir = std::env::temp_dir().join(format!("fasditor-themes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.json"), r#"{"name": "Same", "type": "dark"}"#).unwrap();
        std::fs::write(dir.join("a.json"), r#"{"name": "Same", "type": "light"}"#).unwrap();
        std::fs::write(
            dir.join("c.json"),
            r##"{"name": "Alpha", "type": "dark", "ui": {"chrome": "#010101"}}"##,
        )
        .unwrap();
        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        std::fs::write(dir.join("note.txt"), "{}").unwrap();

        let dark = load_dark().unwrap();
        let light = load_light().unwrap();
        let themes = load_user_themes(&dir, &dark, &light);
        let labels: Vec<&str> = themes.iter().map(|theme| theme.label.as_str()).collect();
        assert_eq!(labels, ["Alpha", "Same", "Same (2)"]);
        assert_eq!(
            themes[0].theme.ui.chrome,
            Color::from_hex("#010101").unwrap()
        );
        // Same-name order follows file name: a.json (light) before b.json.
        assert_eq!(themes[1].theme.kind, fasditor_core::ThemeKind::Light);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
