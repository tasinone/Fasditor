//! Read-only text buffer backed by a rope.
//!
//! The buffer owns the file contents and answers three questions the viewer needs:
//! how many lines there are, what one line says (without its line ending), and which
//! line ending style the file mostly uses. Nothing here touches the filesystem or GPUI.

use ropey::Rope;

/// The line ending style that dominates a file.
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
}

/// A file's text plus its detected line ending style.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    rope: Rope,
    line_ending: LineEnding,
}

impl TextBuffer {
    /// Build a buffer from a whole file's contents.
    pub fn from_string(text: String) -> Self {
        let line_ending = detect_line_ending(&text);
        Self {
            rope: Rope::from_str(&text),
            line_ending,
        }
    }

    /// The dominant line ending style of the file.
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Number of lines. A rope always reports at least one line, even when empty.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// One line's text with its trailing `\n` or `\r\n` removed.
    ///
    /// Returns an empty string for an out-of-range index instead of panicking, because
    /// the view may briefly ask for a line past the end after a reload.
    pub fn line(&self, index: usize) -> String {
        if index >= self.rope.len_lines() {
            return String::new();
        }
        let slice = self.rope.line(index);
        let mut text = slice.to_string();
        if text.ends_with('\n') {
            text.pop();
            if text.ends_with('\r') {
                text.pop();
            }
        }
        text
    }
}

/// Pick the line ending used more often, treating a tie as LF.
fn detect_line_ending(text: &str) -> LineEnding {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            if index > 0 && bytes[index - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    if crlf > lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_one_empty_line() {
        let buffer = TextBuffer::from_string(String::new());
        assert_eq!(buffer.line_count(), 1);
        assert_eq!(buffer.line(0), "");
        assert_eq!(buffer.line_ending(), LineEnding::Lf);
    }

    #[test]
    fn missing_trailing_newline_keeps_last_line() {
        let buffer = TextBuffer::from_string("a\nb".to_string());
        assert_eq!(buffer.line_count(), 2);
        assert_eq!(buffer.line(0), "a");
        assert_eq!(buffer.line(1), "b");
    }

    #[test]
    fn lines_drop_their_own_line_endings() {
        let buffer = TextBuffer::from_string("first\nsecond\r\nthird".to_string());
        assert_eq!(buffer.line(0), "first");
        assert_eq!(buffer.line(1), "second");
        assert_eq!(buffer.line(2), "third");
    }

    #[test]
    fn crlf_file_is_detected() {
        let buffer = TextBuffer::from_string("a\r\nb\r\nc\r\n".to_string());
        assert_eq!(buffer.line_ending(), LineEnding::CrLf);
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line(1), "b");
    }

    #[test]
    fn mixed_endings_pick_the_majority() {
        let buffer = TextBuffer::from_string("a\r\nb\r\nc\r\nd\n".to_string());
        assert_eq!(buffer.line_ending(), LineEnding::CrLf);

        let mostly_lf = TextBuffer::from_string("a\r\nb\nc\n".to_string());
        assert_eq!(mostly_lf.line_ending(), LineEnding::Lf);
    }

    #[test]
    fn a_tie_prefers_lf() {
        let buffer = TextBuffer::from_string("a\r\nb\n".to_string());
        assert_eq!(buffer.line_ending(), LineEnding::Lf);
    }

    #[test]
    fn out_of_range_line_is_empty() {
        let buffer = TextBuffer::from_string("only".to_string());
        assert_eq!(buffer.line(9), "");
    }

    #[test]
    fn line_ending_strings() {
        assert_eq!(LineEnding::Lf.as_str(), "\n");
        assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
    }
}
