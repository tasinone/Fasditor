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
        {
            Language::JavaScript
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
        for ext in ["js", "mjs", "cjs", "JS", ".js"] {
            assert_eq!(Language::from_extension(ext), Language::JavaScript, "{ext}");
        }
    }

    #[test]
    fn everything_else_is_plain_text() {
        for ext in ["", "txt", "rs", "json", "md", "unknown"] {
            assert_eq!(Language::from_extension(ext), Language::PlainText, "{ext}");
        }
    }

    #[test]
    fn display_names() {
        assert_eq!(Language::PlainText.display_name(), "Plain Text");
        assert_eq!(Language::Html.display_name(), "HTML");
        assert_eq!(Language::Css.display_name(), "CSS");
        assert_eq!(Language::JavaScript.display_name(), "JavaScript");
    }
}
