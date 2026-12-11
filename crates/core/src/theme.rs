//! Theme file parsing and validation.
//!
//! Themes are JSON data (AGENTS.md section 8): a `name`, a `type` (`dark` or
//! `light`), a `ui` section with the interface colors and a `syntax` section
//! with the token colors. Colors are hex strings (`#rgb`, `#rrggbb` or
//! `#rrggbbaa`); the five markdown-ish syntax keys may instead be objects with
//! a `color` plus optional `bold`/`italic`/`underline` flags.
//!
//! Parsing is strict: every key in the spec must be present and valid. The
//! fallback-to-built-in rule for missing keys applies to user themes, which
//! load in a later milestone; the built-in files ship complete.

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

/// Parse and validate a theme JSON document.
pub fn parse_theme(text: &str) -> Result<Theme, ThemeError> {
    let root: Value =
        serde_json::from_str(text).map_err(|error| ThemeError::Json(error.to_string()))?;
    let name = string_field(&root, "", "name")?;
    let kind_text = string_field(&root, "", "type")?;
    let kind = match kind_text.as_str() {
        "dark" => ThemeKind::Dark,
        "light" => ThemeKind::Light,
        other => {
            return Err(ThemeError::InvalidValue {
                key: "type".to_string(),
                message: format!("expected 'dark' or 'light', got '{other}'"),
            });
        }
    };
    let ui = object_field(&root, "", "ui")?;
    let syntax = object_field(&root, "", "syntax")?;

    Ok(Theme {
        name,
        kind,
        ui: UiColors {
            chrome: color_field(ui, "ui", "chrome")?,
            panel: color_field(ui, "ui", "panel")?,
            editor: color_field(ui, "ui", "editor")?,
            border: color_field(ui, "ui", "border")?,
            text: color_field(ui, "ui", "text")?,
            text_muted: color_field(ui, "ui", "textMuted")?,
            line_number: color_field(ui, "ui", "lineNumber")?,
            line_number_active: color_field(ui, "ui", "lineNumberActive")?,
            selection: color_field(ui, "ui", "selection")?,
            active_line: color_field(ui, "ui", "activeLine")?,
            hover: color_field(ui, "ui", "hover")?,
            selected: color_field(ui, "ui", "selected")?,
            accent: color_field(ui, "ui", "accent")?,
            cursor: color_field(ui, "ui", "cursor")?,
            search_match: color_field(ui, "ui", "searchMatch")?,
            search_match_active: color_field(ui, "ui", "searchMatchActive")?,
            error: color_field(ui, "ui", "error")?,
            warning: color_field(ui, "ui", "warning")?,
            success: color_field(ui, "ui", "success")?,
        },
        syntax: SyntaxColors {
            comment: syntax_field(syntax, "comment")?,
            keyword: syntax_field(syntax, "keyword")?,
            operator: syntax_field(syntax, "operator")?,
            string: syntax_field(syntax, "string")?,
            number: syntax_field(syntax, "number")?,
            constant: syntax_field(syntax, "constant")?,
            function: syntax_field(syntax, "function")?,
            variable: syntax_field(syntax, "variable")?,
            property: syntax_field(syntax, "property")?,
            type_color: syntax_field(syntax, "type")?,
            tag: syntax_field(syntax, "tag")?,
            attribute: syntax_field(syntax, "attribute")?,
            punctuation: syntax_field(syntax, "punctuation")?,
            meta: syntax_field(syntax, "meta")?,
            regexp: syntax_field(syntax, "regexp")?,
            heading: syntax_field(syntax, "heading")?,
            link: syntax_field(syntax, "link")?,
            emphasis: syntax_field(syntax, "emphasis")?,
            strong: syntax_field(syntax, "strong")?,
            quote: syntax_field(syntax, "quote")?,
            invalid: syntax_field(syntax, "invalid")?,
        },
    })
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

fn object_field<'a>(obj: &'a Value, section: &str, key: &str) -> Result<&'a Value, ThemeError> {
    let value = required(obj, section, key)?;
    if value.as_object().is_some() {
        Ok(value)
    } else {
        Err(ThemeError::InvalidValue {
            key: dotted(section, key),
            message: "expected an object".to_string(),
        })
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

fn color_field(obj: &Value, section: &str, key: &str) -> Result<Color, ThemeError> {
    parse_color(dotted(section, key), required(obj, section, key)?)
}

fn syntax_field(obj: &Value, key: &str) -> Result<SyntaxColor, ThemeError> {
    let dotted_key = dotted("syntax", key);
    let value = required(obj, "syntax", key)?;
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
}
