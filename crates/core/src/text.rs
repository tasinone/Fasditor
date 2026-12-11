//! Line-ending utilities and the word-classification rule shared by movement and
//! deletion. Keeping the rule here means `unicode-segmentation` can replace it later
//! without touching either caller.

/// The two line terminators the editor understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`
    Lf,
    /// `\r\n`
    CrLf,
}

impl LineEnding {
    /// The literal characters this ending writes.
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }

    /// Number of chars this ending occupies in the rope.
    pub fn char_len(self) -> usize {
        match self {
            LineEnding::Lf => 1,
            LineEnding::CrLf => 2,
        }
    }
}

/// Pick the line ending used more often, treating a tie (and a file without any line
/// ending) as LF.
pub fn detect_line_ending(text: &str) -> LineEnding {
    let bytes = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            if index > 0 && bytes[index - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
        index += 1;
    }
    if crlf > lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

/// Indentation style of a buffer: tabs, or a fixed number of spaces (2, 3, 4 or 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    Tabs,
    Spaces(u8),
}

impl Indent {
    /// The text one indent level inserts.
    pub fn unit(self) -> &'static str {
        match self {
            Indent::Tabs => "\t",
            Indent::Spaces(2) => "  ",
            Indent::Spaces(3) => "   ",
            Indent::Spaces(8) => "        ",
            Indent::Spaces(_) => "    ",
        }
    }

    /// How many columns one level is worth. Only meaningful for `Spaces`.
    pub fn width(self) -> usize {
        match self {
            Indent::Tabs => 1,
            Indent::Spaces(width) => width as usize,
        }
    }
}

/// Detect the indentation style of `text`.
///
/// Lines starting with a tab vote for `Tabs`; lines starting with spaces vote
/// for spaces, and the most common change in leading-space count between
/// consecutive lines (counting only 2, 3, 4 and 8) picks the width. Tabs win
/// only when they are strictly more common; with no evidence at all the default
/// is 4 spaces.
pub fn detect_indent(text: &str) -> Indent {
    const WIDTHS: [usize; 4] = [2, 3, 4, 8];
    let mut tab_lines = 0usize;
    let mut space_lines = 0usize;
    let mut delta_counts = [0usize; WIDTHS.len()];
    // Leading-space count of the previous non-blank line, when it was not tabbed.
    let mut prev_leading: Option<usize> = None;

    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match line.chars().next() {
            Some('\t') => {
                tab_lines += 1;
                prev_leading = None;
            }
            Some(' ') => {
                let leading = line.chars().take_while(|ch| *ch == ' ').count();
                space_lines += 1;
                if let Some(prev) = prev_leading {
                    let delta = leading.abs_diff(prev);
                    if let Some(index) = WIDTHS.iter().position(|width| *width == delta) {
                        delta_counts[index] += 1;
                    }
                }
                prev_leading = Some(leading);
            }
            _ => prev_leading = Some(0),
        }
    }

    if tab_lines > space_lines {
        return Indent::Tabs;
    }
    let mut best: Option<(usize, usize)> = None; // (count, width)
    for (index, width) in WIDTHS.iter().enumerate() {
        let count = delta_counts[index];
        if count > 0 && best.is_none_or(|(best_count, _)| count > best_count) {
            best = Some((count, *width));
        }
    }
    match best {
        Some((_, width)) => Indent::Spaces(width as u8),
        None => Indent::Spaces(4),
    }
}

/// Rewrite every line ending in `text` to `ending`.
///
/// Used for text coming from outside the buffer (a paste), so the buffer never
/// gains mixed endings. CRLF and lone CR both count as one ending; text without
/// any ending is returned unchanged apart from the copy.
pub fn normalize_line_endings(text: &str, ending: LineEnding) -> String {
    if ending == LineEnding::Lf && !text.contains('\r') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                // Swallow the LF of a CRLF pair so it becomes one ending.
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(ending.as_str());
            }
            '\n' => out.push_str(ending.as_str()),
            _ => out.push(ch),
        }
    }
    out
}

/// What one character counts as for word movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharClass {
    /// Letters, digits and underscore.
    Word,
    /// Any other non-whitespace character.
    Punctuation,
    /// Spaces, tabs, newlines and carriage returns.
    Whitespace,
}

/// Classify one char. This single function is the swap point for grapheme-correct
/// segmentation later.
pub(crate) fn classify(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punctuation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_write_their_chars() {
        assert_eq!(LineEnding::Lf.as_str(), "\n");
        assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
        assert_eq!(LineEnding::Lf.char_len(), 1);
        assert_eq!(LineEnding::CrLf.char_len(), 2);
    }

    #[test]
    fn normalize_to_lf_rewrites_crlf_and_lone_cr() {
        assert_eq!(
            normalize_line_endings("a\r\nb\rc\n", LineEnding::Lf),
            "a\nb\nc\n"
        );
        assert_eq!(normalize_line_endings("plain", LineEnding::Lf), "plain");
        assert_eq!(normalize_line_endings("", LineEnding::Lf), "");
    }

    #[test]
    fn normalize_to_crlf_rewrites_lf_without_doubling() {
        assert_eq!(
            normalize_line_endings("a\r\nb\rc\n", LineEnding::CrLf),
            "a\r\nb\r\nc\r\n"
        );
        assert_eq!(normalize_line_endings("plain", LineEnding::CrLf), "plain");
        assert_eq!(normalize_line_endings("\n", LineEnding::CrLf), "\r\n");
        assert_eq!(normalize_line_endings("\r\n", LineEnding::CrLf), "\r\n");
    }

    #[test]
    fn indent_units() {
        assert_eq!(Indent::Tabs.unit(), "\t");
        assert_eq!(Indent::Spaces(2).unit(), "  ");
        assert_eq!(Indent::Spaces(3).unit(), "   ");
        assert_eq!(Indent::Spaces(4).unit(), "    ");
        assert_eq!(Indent::Spaces(8).unit(), "        ");
    }

    #[test]
    fn detects_tab_indentation() {
        assert_eq!(detect_indent("a\n\tb\n\t\tc\n"), Indent::Tabs);
        // Majority of tabbed lines wins over a stray space-indented line.
        assert_eq!(detect_indent("\ta\n\tb\n c\n"), Indent::Tabs);
    }

    #[test]
    fn detects_space_widths_from_delta_counts() {
        assert_eq!(detect_indent("a\n  b\n  c\n    d\n"), Indent::Spaces(2));
        assert_eq!(detect_indent("a\n   b\n   c\n      d\n"), Indent::Spaces(3));
        assert_eq!(
            detect_indent("a\n    b\n        c\n    d\n"),
            Indent::Spaces(4)
        );
        assert_eq!(detect_indent("a\n        b\n"), Indent::Spaces(8));
    }

    #[test]
    fn indent_detection_defaults_to_four_spaces() {
        assert_eq!(detect_indent(""), Indent::Spaces(4));
        assert_eq!(detect_indent("plain\ntext\n"), Indent::Spaces(4));
        // Indented but with no 2/3/4/8 delta anywhere.
        assert_eq!(detect_indent("a\n b\n"), Indent::Spaces(4));
    }

    #[test]
    fn indent_tie_between_tabs_and_spaces_goes_to_spaces() {
        // Two tabbed lines, two space-indented: tabs do not win the tie.
        assert_eq!(detect_indent("\ta\n\tb\n  c\n    d\n"), Indent::Spaces(2));
    }

    #[test]
    fn classifies_word_punctuation_and_space() {
        assert_eq!(classify('a'), CharClass::Word);
        assert_eq!(classify('Z'), CharClass::Word);
        assert_eq!(classify('7'), CharClass::Word);
        assert_eq!(classify('_'), CharClass::Word);
        // Non-ASCII letters count as word characters.
        assert_eq!(classify('é'), CharClass::Word);
        assert_eq!(classify('世'), CharClass::Word);
        assert_eq!(classify('.'), CharClass::Punctuation);
        assert_eq!(classify('-'), CharClass::Punctuation);
        assert_eq!(classify(' '), CharClass::Whitespace);
        assert_eq!(classify('\n'), CharClass::Whitespace);
        assert_eq!(classify('\r'), CharClass::Whitespace);
    }
}
