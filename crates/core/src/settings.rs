//! The one settings struct: user preferences persisted as a small JSON file.
//!
//! Serialization is hand-rolled over `serde_json::Value` (already a core
//! dependency) so no new crate is needed. Unknown keys are ignored and each
//! field falls back to its default when missing or invalid, so a damaged or
//! hand-edited file can never break startup.

use crate::theme::ThemeKind;

/// Sidebar width limits, shared with the divider drag logic.
pub const SIDEBAR_MIN_WIDTH: f32 = 160.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 600.0;
/// Code font size limits (zoom range).
pub const FONT_MIN_SIZE: f32 = 8.0;
pub const FONT_MAX_SIZE: f32 = 40.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    /// `None` means "follow the OS appearance" (first launch default).
    pub theme: Option<ThemeKind>,
    /// File name (inside the themes folder) of the active user theme.
    /// Wins over `theme` when that file still exists at startup.
    pub theme_file: Option<String>,
    pub word_wrap: bool,
    pub font_size: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sidebar_visible: true,
            sidebar_width: 240.0,
            theme: None,
            theme_file: None,
            word_wrap: false,
            font_size: 14.0,
        }
    }
}

impl Settings {
    pub fn to_json(&self) -> String {
        let theme = match self.theme {
            Some(ThemeKind::Dark) => "dark",
            Some(ThemeKind::Light) => "light",
            None => "",
        };
        serde_json::json!({
            "sidebarVisible": self.sidebar_visible,
            "sidebarWidth": self.sidebar_width,
            "theme": theme,
            "themeFile": self.theme_file.as_deref().unwrap_or(""),
            "wordWrap": self.word_wrap,
            "fontSize": self.font_size,
        })
        .to_string()
    }

    /// Parse settings JSON. Returns `None` for text that is not a JSON
    /// object at all; individual bad fields fall back to defaults.
    pub fn from_json(text: &str) -> Option<Settings> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        let defaults = Settings::default();
        let bool_field = |key: &str| {
            object
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(match key {
                    "sidebarVisible" => defaults.sidebar_visible,
                    "wordWrap" => defaults.word_wrap,
                    _ => false,
                })
        };
        let num_field = |key: &str, fallback: f32, min: f32, max: f32| {
            object
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .map(|n| (n as f32).clamp(min, max))
                .unwrap_or(fallback)
        };
        Some(Settings {
            sidebar_visible: bool_field("sidebarVisible"),
            sidebar_width: num_field(
                "sidebarWidth",
                defaults.sidebar_width,
                SIDEBAR_MIN_WIDTH,
                SIDEBAR_MAX_WIDTH,
            ),
            theme: match object.get("theme").and_then(serde_json::Value::as_str) {
                Some("dark") => Some(ThemeKind::Dark),
                Some("light") => Some(ThemeKind::Light),
                _ => None,
            },
            // A bare file name only: anything path-like is ignored so a
            // hand-edited settings file cannot point outside the folder.
            theme_file: match object.get("themeFile").and_then(serde_json::Value::as_str) {
                Some(name) if !name.is_empty() && !name.contains('/') && !name.contains('\\') => {
                    Some(name.to_string())
                }
                _ => None,
            },
            word_wrap: bool_field("wordWrap"),
            font_size: num_field("fontSize", defaults.font_size, FONT_MIN_SIZE, FONT_MAX_SIZE),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_all_fields() {
        let settings = Settings {
            sidebar_visible: false,
            sidebar_width: 320.5,
            theme: Some(ThemeKind::Light),
            theme_file: Some("mine.json".to_string()),
            word_wrap: true,
            font_size: 18.0,
        };
        assert_eq!(Settings::from_json(&settings.to_json()), Some(settings));
    }

    #[test]
    fn defaults_roundtrip_keeps_os_theme() {
        let parsed = Settings::from_json(&Settings::default().to_json());
        assert_eq!(parsed, Some(Settings::default()));
    }

    #[test]
    fn junk_and_partial_json_fall_back_to_defaults() {
        assert_eq!(Settings::from_json("not json"), None);
        assert_eq!(Settings::from_json("[1, 2]"), None);
        assert_eq!(
            Settings::from_json("{}"),
            Some(Settings::default()),
            "empty object: every field default"
        );
        let partial = Settings::from_json(r#"{"sidebarVisible": false}"#).unwrap_or_default();
        assert!(!partial.sidebar_visible);
        assert_eq!(partial.sidebar_width, 240.0);
        assert_eq!(partial.theme, None);
    }

    #[test]
    fn out_of_range_numbers_are_clamped() {
        let parsed =
            Settings::from_json(r#"{"sidebarWidth": 5000, "fontSize": 2}"#).unwrap_or_default();
        assert_eq!(parsed.sidebar_width, SIDEBAR_MAX_WIDTH);
        assert_eq!(parsed.font_size, FONT_MIN_SIZE);
        let parsed =
            Settings::from_json(r#"{"sidebarWidth": 10, "fontSize": 99}"#).unwrap_or_default();
        assert_eq!(parsed.sidebar_width, SIDEBAR_MIN_WIDTH);
        assert_eq!(parsed.font_size, FONT_MAX_SIZE);
    }

    #[test]
    fn theme_file_must_be_a_bare_file_name() {
        let parsed = Settings::from_json(r#"{"themeFile": "mine.json"}"#).unwrap_or_default();
        assert_eq!(parsed.theme_file.as_deref(), Some("mine.json"));
        for bad in [
            r#"{"themeFile": "../mine.json"}"#,
            r#"{"themeFile": "a/b.json"}"#,
            r#"{"themeFile": ""}"#,
            r#"{"themeFile": 3}"#,
        ] {
            assert_eq!(
                Settings::from_json(bad).unwrap_or_default().theme_file,
                None,
                "{bad}"
            );
        }
    }

    #[test]
    fn wrong_types_fall_back_per_field() {
        let parsed =
            Settings::from_json(r#"{"sidebarVisible": "yes", "sidebarWidth": "wide", "theme": 3}"#)
                .unwrap_or_default();
        assert_eq!(parsed, Settings::default());
    }
}
