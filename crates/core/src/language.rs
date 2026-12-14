//! Language detection from a file extension.
//!
//! Only the languages with a grammar in the app are listed; everything else is
//! `PlainText` and simply gets no highlighting. Names match the status bar
//! display (`Plain Text`, `HTML`, …).

/// A detected language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    PlainText,
    Html,
    Css,
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    Xml,
    Php,
    Json,
    Markdown,
}

impl Language {
    /// Detect from a file extension (with or without a leading dot,
    /// case-insensitive). Unknown or missing extensions are plain text.
    pub fn from_extension(extension: &str) -> Language {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        if extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm") {
            Language::Html
        } else if extension.eq_ignore_ascii_case("css") {
            Language::Css
        } else if extension.eq_ignore_ascii_case("js")
            || extension.eq_ignore_ascii_case("mjs")
            || extension.eq_ignore_ascii_case("cjs")
            || extension.eq_ignore_ascii_case("jsx")
        {
            Language::JavaScript
        } else if extension.eq_ignore_ascii_case("ts")
            || extension.eq_ignore_ascii_case("mts")
            || extension.eq_ignore_ascii_case("cts")
        {
            Language::TypeScript
        } else if extension.eq_ignore_ascii_case("tsx") {
            Language::Tsx
        } else if extension.eq_ignore_ascii_case("py")
            || extension.eq_ignore_ascii_case("pyi")
            || extension.eq_ignore_ascii_case("pyw")
        {
            Language::Python
        } else if extension.eq_ignore_ascii_case("xml")
            || extension.eq_ignore_ascii_case("xsl")
            || extension.eq_ignore_ascii_case("xsd")
            || extension.eq_ignore_ascii_case("svg")
        {
            Language::Xml
        } else if extension.eq_ignore_ascii_case("php") || extension.eq_ignore_ascii_case("phtml") {
            Language::Php
        } else if extension.eq_ignore_ascii_case("json")
            || extension.eq_ignore_ascii_case("jsonc")
            || extension.eq_ignore_ascii_case("jsonl")
        {
            Language::Json
        } else if extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        {
            Language::Markdown
        } else {
            Language::PlainText
        }
    }

    /// The name shown in the status bar.
    pub fn display_name(self) -> &'static str {
        match self {
            Language::PlainText => "Plain Text",
            Language::Html => "HTML",
            Language::Css => "CSS",
            Language::JavaScript => "JavaScript",
            Language::TypeScript => "TypeScript",
            Language::Tsx => "TSX",
            Language::Python => "Python",
            Language::Xml => "XML",
            Language::Php => "PHP",
            Language::Json => "JSON",
            Language::Markdown => "Markdown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_html_extensions() {
        for ext in ["html", "htm", "HTML", "Htm", ".html"] {
            assert_eq!(Language::from_extension(ext), Language::Html, "{ext}");
        }
    }

    #[test]
    fn detects_css_extension() {
        for ext in ["css", "CSS", ".css"] {
            assert_eq!(Language::from_extension(ext), Language::Css, "{ext}");
        }
    }

    #[test]
    fn detects_javascript_extensions() {
        for ext in ["js", "mjs", "cjs", "jsx", "JS", ".js"] {
            assert_eq!(Language::from_extension(ext), Language::JavaScript, "{ext}");
        }
    }

    #[test]
    fn detects_added_languages() {
        for (exts, want) in [
            (vec!["ts", "mts", "cts", "TS", ".ts"], Language::TypeScript),
            (vec!["tsx"], Language::Tsx),
            (vec!["py", "pyi", "pyw"], Language::Python),
            (vec!["xml", "xsl", "xsd", "svg"], Language::Xml),
            (vec!["php", "phtml"], Language::Php),
            (vec!["json", "jsonc", "jsonl"], Language::Json),
            (vec!["md", "markdown"], Language::Markdown),
        ] {
            for ext in exts {
                assert_eq!(Language::from_extension(ext), want, "{ext}");
            }
        }
    }

    #[test]
    fn everything_else_is_plain_text() {
        for ext in ["", "txt", "rs", "unknown"] {
            assert_eq!(Language::from_extension(ext), Language::PlainText, "{ext}");
        }
    }

    #[test]
    fn display_names() {
        assert_eq!(Language::PlainText.display_name(), "Plain Text");
        assert_eq!(Language::Html.display_name(), "HTML");
        assert_eq!(Language::Css.display_name(), "CSS");
        assert_eq!(Language::JavaScript.display_name(), "JavaScript");
        assert_eq!(Language::TypeScript.display_name(), "TypeScript");
        assert_eq!(Language::Tsx.display_name(), "TSX");
        assert_eq!(Language::Python.display_name(), "Python");
        assert_eq!(Language::Xml.display_name(), "XML");
        assert_eq!(Language::Php.display_name(), "PHP");
        assert_eq!(Language::Json.display_name(), "JSON");
        assert_eq!(Language::Markdown.display_name(), "Markdown");
    }
}
