//! Theme file parsing and validation.
//!
//! Themes are JSON data (AGENTS.md section 8): a `name`, a `type` (`dark` or
//! `light`), a `ui` section with the interface colors and a `syntax` section
//! with the token colors. Colors are hex strings (`#rgb`, `#rrggbb` or
//! `#rrggbbaa`); the five markdown-ish syntax keys may instead be objects with
//! a `color` plus optional `bold`/`italic`/`underline` flags.
//!
//! Built-in themes parse strictly (`parse_theme`): every key must be
//! present and valid. User themes (`parse_user_theme`) fall back to the
//! built-in theme of the same `type` for every omitted key.

use serde_json::Value;

/// One RGBA color, channels 0–255.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    /// Parse `#rgb`, `#rrggbb` or `#rrggbbaa` (alpha defaults to opaque).
    pub fn from_hex(text: &str) -> Option<Color> {
        let hex = text.strip_prefix('#')?;
        let byte = |pair: &str| u8::from_str_radix(pair, 16).ok();
        match hex.len() {
            3 => Some(Color {
                r: byte(&hex[0..1])? * 17,
                g: byte(&hex[1..2])? * 17,
                b: byte(&hex[2..3])? * 17,
                a: 255,
            }),
            6 => Some(Color {
                r: byte(&hex[0..2])?,
                g: byte(&hex[2..4])?,
                b: byte(&hex[4..6])?,
                a: 255,
            }),
            8 => Some(Color {
                r: byte(&hex[0..2])?,
                g: byte(&hex[2..4])?,
                b: byte(&hex[4..6])?,
                a: byte(&hex[6..8])?,
            }),
            _ => None,
        }
    }
}

/// Whether a theme is the dark or the light built-in variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
}

/// The interface colors of a theme (`ui` section).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiColors {
    pub chrome: Color,
    pub panel: Color,
    pub editor: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub line_number: Color,
    pub line_number_active: Color,
    pub selection: Color,
    pub active_line: Color,
    pub hover: Color,
    pub selected: Color,
    pub accent: Color,
    pub cursor: Color,
    pub search_match: Color,
    pub search_match_active: Color,
    pub error: Color,
    pub warning: Color,
    pub success: Color,
}

/// One syntax token color, with optional text style flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxColor {
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl SyntaxColor {
    fn plain(color: Color) -> Self {
        Self {
            color,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

/// The token colors of a theme (`syntax` section).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxColors {
    pub comment: SyntaxColor,
    pub keyword: SyntaxColor,
    pub operator: SyntaxColor,
    pub string: SyntaxColor,
    pub number: SyntaxColor,
    pub constant: SyntaxColor,
    pub function: SyntaxColor,
    pub variable: SyntaxColor,
    pub property: SyntaxColor,
    pub type_color: SyntaxColor,
    pub tag: SyntaxColor,
    pub attribute: SyntaxColor,
    pub punctuation: SyntaxColor,
    pub meta: SyntaxColor,
    pub regexp: SyntaxColor,
    pub heading: SyntaxColor,
    pub link: SyntaxColor,
    pub emphasis: SyntaxColor,
    pub strong: SyntaxColor,
    pub quote: SyntaxColor,
    pub invalid: SyntaxColor,
}

/// One syntax token kind, mirroring the `syntax` keys of a theme file.
///
/// Highlighting maps tree-sitter captures onto these keys (see `Theme::syntax`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxKey {
    Comment,
    Keyword,
    Operator,
    String,
    Number,
    Constant,
    Function,
    Variable,
    Property,
    Type,
    Tag,
    Attribute,
    Punctuation,
    Meta,
    Regexp,
    Heading,
    Link,
    Emphasis,
    Strong,
    Quote,
    Invalid,
}

/// A parsed, validated theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub kind: ThemeKind,
    pub ui: UiColors,
    pub syntax: SyntaxColors,
}

impl Theme {
    /// The color for one syntax token kind.
    pub fn syntax_color(&self, key: SyntaxKey) -> SyntaxColor {
        match key {
            SyntaxKey::Comment => self.syntax.comment,
            SyntaxKey::Keyword => self.syntax.keyword,
            SyntaxKey::Operator => self.syntax.operator,
            SyntaxKey::String => self.syntax.string,
            SyntaxKey::Number => self.syntax.number,
            SyntaxKey::Constant => self.syntax.constant,
            SyntaxKey::Function => self.syntax.function,
            SyntaxKey::Variable => self.syntax.variable,
            SyntaxKey::Property => self.syntax.property,
            SyntaxKey::Type => self.syntax.type_color,
            SyntaxKey::Tag => self.syntax.tag,
            SyntaxKey::Attribute => self.syntax.attribute,
            SyntaxKey::Punctuation => self.syntax.punctuation,
            SyntaxKey::Meta => self.syntax.meta,
            SyntaxKey::Regexp => self.syntax.regexp,
            SyntaxKey::Heading => self.syntax.heading,
            SyntaxKey::Link => self.syntax.link,
            SyntaxKey::Emphasis => self.syntax.emphasis,
            SyntaxKey::Strong => self.syntax.strong,
            SyntaxKey::Quote => self.syntax.quote,
            SyntaxKey::Invalid => self.syntax.invalid,
        }
    }
}

/// Why a theme file could not be used.
#[derive(Debug)]
pub enum ThemeError {
    /// The text is not valid JSON.
    Json(String),
    /// A required key is absent (dotted path, e.g. `ui.editor`).
    MissingKey(String),
    /// A color value is not a valid hex string.
    InvalidColor { key: String, value: String },
    /// A value has the wrong JSON shape (e.g. `type` is not dark/light).
    InvalidValue { key: String, message: String },
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ThemeError::Json(detail) => write!(formatter, "invalid theme JSON: {detail}"),
            ThemeError::MissingKey(key) => write!(formatter, "theme is missing '{key}'"),
            ThemeError::InvalidColor { key, value } => {
                write!(
                    formatter,
                    "theme key '{key}' is not a valid color: '{value}'"
                )
            }
            ThemeError::InvalidValue { key, message } => {
                write!(formatter, "theme key '{key}': {message}")
            }
        }
    }
}

impl std::error::Error for ThemeError {}

/// Parse and validate a theme JSON document. Strict: every key required.
pub fn parse_theme(text: &str) -> Result<Theme, ThemeError> {
    let root: Value =
        serde_json::from_str(text).map_err(|error| ThemeError::Json(error.to_string()))?;
    parse_document(&root, None)
}

/// Parse a user theme document. Keys the document omits fall back to the
/// built-in theme of the same `type` (the dark built-in when `type` itself
/// is omitted); keys that are present but invalid are still errors.
pub fn parse_user_theme(text: &str, dark: &Theme, light: &Theme) -> Result<Theme, ThemeError> {
    let root: Value =
        serde_json::from_str(text).map_err(|error| ThemeError::Json(error.to_string()))?;
    let fallback = match root.get("type").and_then(Value::as_str) {
        Some("light") => light,
        _ => dark,
    };
    parse_document(&root, Some(fallback))
}

fn parse_document(root: &Value, fallback: Option<&Theme>) -> Result<Theme, ThemeError> {
    let name = match string_field(root, "", "name") {
        Ok(name) => name,
        Err(ThemeError::MissingKey(_)) => match fallback {
            Some(fallback) => fallback.name.clone(),
            None => return Err(ThemeError::MissingKey("name".to_string())),
        },
        Err(error) => return Err(error),
    };
    let kind = match string_field(root, "", "type") {
        Ok(kind_text) => match kind_text.as_str() {
            "dark" => ThemeKind::Dark,
            "light" => ThemeKind::Light,
            other => {
                return Err(ThemeError::InvalidValue {
                    key: "type".to_string(),
                    message: format!("expected 'dark' or 'light', got '{other}'"),
                });
            }
        },
        Err(ThemeError::MissingKey(_)) => match fallback {
            Some(fallback) => fallback.kind,
            None => return Err(ThemeError::MissingKey("type".to_string())),
        },
        Err(error) => return Err(error),
    };
    let allow_missing = fallback.is_some();
    let ui = section(root, "ui", allow_missing)?;
    let syntax = section(root, "syntax", allow_missing)?;
    let ui_or = |pick: fn(&UiColors) -> Color, key: &str| {
        color_field_or(&ui, "ui", key, fallback.map(|theme| pick(&theme.ui)))
    };
    let syntax_or = |pick: fn(&SyntaxColors) -> SyntaxColor, key: &str| {
        syntax_field_or(&syntax, key, fallback.map(|theme| pick(&theme.syntax)))
    };

    Ok(Theme {
        name,
        kind,
        ui: UiColors {
            chrome: ui_or(|u| u.chrome, "chrome")?,
            panel: ui_or(|u| u.panel, "panel")?,
            editor: ui_or(|u| u.editor, "editor")?,
            border: ui_or(|u| u.border, "border")?,
            text: ui_or(|u| u.text, "text")?,
            text_muted: ui_or(|u| u.text_muted, "textMuted")?,
            line_number: ui_or(|u| u.line_number, "lineNumber")?,
            line_number_active: ui_or(|u| u.line_number_active, "lineNumberActive")?,
            selection: ui_or(|u| u.selection, "selection")?,
            active_line: ui_or(|u| u.active_line, "activeLine")?,
            hover: ui_or(|u| u.hover, "hover")?,
            selected: ui_or(|u| u.selected, "selected")?,
            accent: ui_or(|u| u.accent, "accent")?,
            cursor: ui_or(|u| u.cursor, "cursor")?,
            search_match: ui_or(|u| u.search_match, "searchMatch")?,
            search_match_active: ui_or(|u| u.search_match_active, "searchMatchActive")?,
            error: ui_or(|u| u.error, "error")?,
            warning: ui_or(|u| u.warning, "warning")?,
            success: ui_or(|u| u.success, "success")?,
        },
        syntax: SyntaxColors {
            comment: syntax_or(|s| s.comment, "comment")?,
            keyword: syntax_or(|s| s.keyword, "keyword")?,
            operator: syntax_or(|s| s.operator, "operator")?,
            string: syntax_or(|s| s.string, "string")?,
            number: syntax_or(|s| s.number, "number")?,
            constant: syntax_or(|s| s.constant, "constant")?,
            function: syntax_or(|s| s.function, "function")?,
            variable: syntax_or(|s| s.variable, "variable")?,
            property: syntax_or(|s| s.property, "property")?,
            type_color: syntax_or(|s| s.type_color, "type")?,
            tag: syntax_or(|s| s.tag, "tag")?,
            attribute: syntax_or(|s| s.attribute, "attribute")?,
            punctuation: syntax_or(|s| s.punctuation, "punctuation")?,
            meta: syntax_or(|s| s.meta, "meta")?,
            regexp: syntax_or(|s| s.regexp, "regexp")?,
            heading: syntax_or(|s| s.heading, "heading")?,
            link: syntax_or(|s| s.link, "link")?,
            emphasis: syntax_or(|s| s.emphasis, "emphasis")?,
            strong: syntax_or(|s| s.strong, "strong")?,
            quote: syntax_or(|s| s.quote, "quote")?,
            invalid: syntax_or(|s| s.invalid, "invalid")?,
        },
    })
}

/// One top-level section (`ui`/`syntax`) of a theme document. With
/// `allow_missing` an absent section reads as an empty object, so every
/// key falls back individually; a present non-object is always an error.
fn section(root: &Value, key: &str, allow_missing: bool) -> Result<Value, ThemeError> {
    match root.as_object().and_then(|map| map.get(key)) {
        Some(value) if value.as_object().is_some() => Ok(value.clone()),
        Some(_) => Err(ThemeError::InvalidValue {
            key: key.to_string(),
            message: "expected an object".to_string(),
        }),
        None => {
            if allow_missing {
                Ok(Value::Object(serde_json::Map::new()))
            } else {
                Err(ThemeError::MissingKey(key.to_string()))
            }
        }
    }
}

fn dotted(section: &str, key: &str) -> String {
    if section.is_empty() {
        key.to_string()
    } else {
        format!("{section}.{key}")
    }
}

fn required<'a>(obj: &'a Value, section: &str, key: &str) -> Result<&'a Value, ThemeError> {
    let map = obj.as_object().ok_or_else(|| ThemeError::InvalidValue {
        key: dotted(section, key),
        message: "expected an object".to_string(),
    })?;
    map.get(key)
        .ok_or_else(|| ThemeError::MissingKey(dotted(section, key)))
}

fn string_field(obj: &Value, section: &str, key: &str) -> Result<String, ThemeError> {
    match required(obj, section, key)?.as_str() {
        Some(text) => Ok(text.to_string()),
        None => Err(ThemeError::InvalidValue {
            key: dotted(section, key),
            message: "expected a string".to_string(),
        }),
    }
}

fn parse_color(key: String, value: &Value) -> Result<Color, ThemeError> {
    match value.as_str().and_then(Color::from_hex) {
        Some(color) => Ok(color),
        None => Err(ThemeError::InvalidColor {
            key,
            value: value.to_string(),
        }),
    }
}

fn color_field_or(
    obj: &Value,
    section: &str,
    key: &str,
    fallback: Option<Color>,
) -> Result<Color, ThemeError> {
    match required(obj, section, key) {
        Ok(value) => parse_color(dotted(section, key), value),
        Err(ThemeError::MissingKey(_)) => match fallback {
            Some(color) => Ok(color),
            None => Err(ThemeError::MissingKey(dotted(section, key))),
        },
        Err(error) => Err(error),
    }
}

fn syntax_field_or(
    obj: &Value,
    key: &str,
    fallback: Option<SyntaxColor>,
) -> Result<SyntaxColor, ThemeError> {
    let dotted_key = dotted("syntax", key);
    let value = match required(obj, "syntax", key) {
        Ok(value) => value,
        Err(ThemeError::MissingKey(_)) => {
            return match fallback {
                Some(color) => Ok(color),
                None => Err(ThemeError::MissingKey(dotted_key)),
            };
        }
        Err(error) => return Err(error),
    };
    if value.as_str().is_some() {
        return Ok(SyntaxColor::plain(parse_color(dotted_key, value)?));
    }
    let color = parse_color(dotted_key.clone(), required(value, &dotted_key, "color")?)?;
    let flag = |name: &str| -> Result<bool, ThemeError> {
        match value.as_object().and_then(|map| map.get(name)) {
            None => Ok(false),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(ThemeError::InvalidValue {
                key: dotted(&dotted_key, name),
                message: "expected a boolean".to_string(),
            }),
        }
    };
    Ok(SyntaxColor {
        color,
        bold: flag("bold")?,
        italic: flag("italic")?,
        underline: flag("underline")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK_JSON: &str = include_str!("../../../assets/themes/fasditor-dark.json");
    const LIGHT_JSON: &str = include_str!("../../../assets/themes/fasditor-light.json");

    /// A minimal but complete theme document; tests mutate copies of it.
    fn sample() -> String {
        let ui_color = |key: &str| format!(r##""{key}": "#112233""##);
        let ui_keys = [
            "chrome",
            "panel",
            "editor",
            "border",
            "text",
            "textMuted",
            "lineNumber",
            "lineNumberActive",
            "selection",
            "activeLine",
            "hover",
            "selected",
            "accent",
            "cursor",
            "searchMatch",
            "searchMatchActive",
            "error",
            "warning",
            "success",
        ];
        let syntax_keys = [
            "comment",
            "keyword",
            "operator",
            "string",
            "number",
            "constant",
            "function",
            "variable",
            "property",
            "type",
            "tag",
            "attribute",
            "punctuation",
            "meta",
            "regexp",
            "invalid",
        ];
        let ui: Vec<String> = ui_keys.iter().map(|key| ui_color(key)).collect();
        let mut syntax: Vec<String> = syntax_keys
            .iter()
            .map(|key| format!(r##""{key}": "#445566""##))
            .collect();
        syntax.push(r##""heading": {"color": "#778899", "bold": true}"##.to_string());
        syntax.push(r##""link": {"color": "#778899", "underline": true}"##.to_string());
        syntax.push(r##""emphasis": {"color": "#778899", "italic": true}"##.to_string());
        syntax.push(r##""strong": {"color": "#778899", "bold": true}"##.to_string());
        syntax.push(r##""quote": {"color": "#778899", "italic": true}"##.to_string());
        format!(
            r#"{{"name": "Test Dark", "type": "dark", "ui": {{{}}}, "syntax": {{{}}}}}"#,
            ui.join(", "),
            syntax.join(", ")
        )
    }

    #[test]
    fn shipped_themes_parse_and_are_complete() {
        let dark = parse_theme(DARK_JSON).expect("dark theme");
        assert_eq!(dark.name, "Fasditor Dark");
        assert_eq!(dark.kind, ThemeKind::Dark);
        assert_eq!(dark.ui.editor, Color::from_hex("#1e1e2e").expect("hex"));

        let light = parse_theme(LIGHT_JSON).expect("light theme");
        assert_eq!(light.name, "Fasditor Light");
        assert_eq!(light.kind, ThemeKind::Light);
        assert_eq!(light.ui.editor, Color::from_hex("#eff1f5").expect("hex"));
    }

    #[test]
    fn parses_hex_forms() {
        assert_eq!(
            Color::from_hex("#abc"),
            Some(Color {
                r: 0xaa,
                g: 0xbb,
                b: 0xcc,
                a: 255
            })
        );
        assert_eq!(
            Color::from_hex("#a1b2c3"),
            Some(Color {
                r: 0xa1,
                g: 0xb2,
                b: 0xc3,
                a: 255
            })
        );
        assert_eq!(
            Color::from_hex("#a1b2c340"),
            Some(Color {
                r: 0xa1,
                g: 0xb2,
                b: 0xc3,
                a: 0x40
            })
        );
        for bad in ["", "112233", "#12", "#1234", "#12345", "#gggggg"] {
            assert_eq!(Color::from_hex(bad), None, "{bad} must be rejected");
        }
    }

    #[test]
    fn parses_sample_theme_with_style_objects() {
        let theme = parse_theme(&sample()).expect("sample theme");
        assert_eq!(theme.ui.chrome.r, 0x11);
        assert_eq!(theme.syntax.keyword.color.r, 0x44);
        assert!(!theme.syntax.keyword.bold);
        assert!(theme.syntax.heading.bold);
        assert!(theme.syntax.link.underline);
        assert!(theme.syntax.emphasis.italic);
    }

    #[test]
    fn rejects_invalid_documents() {
        assert!(matches!(parse_theme("not json"), Err(ThemeError::Json(_))));

        let missing = sample().replace(r##""editor": "#112233","##, "");
        match parse_theme(&missing) {
            Err(ThemeError::MissingKey(key)) => assert_eq!(key, "ui.editor"),
            other => panic!("expected MissingKey, got {other:?}"),
        }

        let bad_color = sample().replace("#112233", "red");
        match parse_theme(&bad_color) {
            Err(ThemeError::InvalidColor { key, .. }) => assert_eq!(key, "ui.chrome"),
            other => panic!("expected InvalidColor, got {other:?}"),
        }

        let bad_kind = sample().replace(r##""type": "dark""##, r##""type": "sepia""##);
        match parse_theme(&bad_kind) {
            Err(ThemeError::InvalidValue { key, .. }) => assert_eq!(key, "type"),
            other => panic!("expected InvalidValue, got {other:?}"),
        }
    }

    #[test]
    fn user_theme_fills_missing_keys_from_same_type_builtin() {
        let dark = parse_theme(DARK_JSON).expect("dark");
        let light = parse_theme(LIGHT_JSON).expect("light");
        let text = r##"{"name": "Mine", "type": "light", "ui": {"editor": "#010203"}, "syntax": {"keyword": "#040506"}}"##;
        let theme = parse_user_theme(text, &dark, &light).expect("user theme");
        assert_eq!(theme.name, "Mine");
        assert_eq!(theme.kind, ThemeKind::Light);
        assert_eq!(theme.ui.editor, Color::from_hex("#010203").unwrap());
        assert_eq!(
            theme.syntax.keyword.color,
            Color::from_hex("#040506").unwrap()
        );
        assert_eq!(theme.ui.chrome, light.ui.chrome);
        assert_eq!(theme.syntax.comment, light.syntax.comment);
    }

    #[test]
    fn user_theme_missing_type_and_name_use_dark_builtin() {
        let dark = parse_theme(DARK_JSON).expect("dark");
        let light = parse_theme(LIGHT_JSON).expect("light");
        let theme = parse_user_theme("{}", &dark, &light).expect("user theme");
        assert_eq!(theme.name, dark.name);
        assert_eq!(theme.kind, ThemeKind::Dark);
        assert_eq!(theme.ui, dark.ui);
        assert_eq!(theme.syntax, dark.syntax);
    }

    #[test]
    fn user_theme_present_but_invalid_values_still_fail() {
        let dark = parse_theme(DARK_JSON).expect("dark");
        let light = parse_theme(LIGHT_JSON).expect("light");
        let bad_color = r#"{"name": "X", "type": "dark", "ui": {"chrome": "red"}}"#;
        assert!(matches!(
            parse_user_theme(bad_color, &dark, &light),
            Err(ThemeError::InvalidColor { .. })
        ));
        let bad_kind = r#"{"name": "X", "type": "sepia"}"#;
        assert!(matches!(
            parse_user_theme(bad_kind, &dark, &light),
            Err(ThemeError::InvalidValue { .. })
        ));
        let bad_section = r#"{"name": "X", "type": "dark", "ui": 3}"#;
        assert!(parse_user_theme(bad_section, &dark, &light).is_err());
    }
}
