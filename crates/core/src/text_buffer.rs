//! Read-only text buffer backed by a rope.
//!
//! The buffer owns the file contents and answers three questions the viewer needs:
//! how many lines there are, what one line says (without its line ending), and which
//! line ending style the file mostly uses. Nothing here touches the filesystem or GPUI.

use std::ops::Range;

use ropey::Rope;

use crate::text::{LineEnding, detect_line_ending};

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

    /// Set the line ending style used when saving. Stored text is untouched;
    /// saving normalizes every ending to this style, so toggling converts
    /// the file on the next save.
    pub fn set_line_ending(&mut self, ending: LineEnding) {
        self.line_ending = ending;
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

    /// Byte offset of a char position, clamped to the buffer. Used to hand
    /// byte ranges to tree-sitter, which counts bytes.
    pub fn byte_of_char(&self, char_index: usize) -> usize {
        let index = char_index.min(self.rope.len_chars());
        self.rope.char_to_byte(index)
    }

    /// Total number of chars. All editor positions are char offsets into this space.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// The char at a position, or `None` past the end.
    pub fn char_at(&self, index: usize) -> Option<char> {
        if index < self.rope.len_chars() {
            Some(self.rope.char(index))
        } else {
            None
        }
    }

    /// UTF-16 code-unit offset for a char offset. Used to talk to platform text
    /// services, which count UTF-16 units rather than chars.
    pub fn char_to_utf16(&self, char_index: usize) -> usize {
        let index = char_index.min(self.rope.len_chars());
        self.rope.char_to_utf16_cu(index)
    }

    /// Char offset for a UTF-16 code-unit offset, clamped to the buffer.
    pub fn utf16_to_char(&self, utf16_index: usize) -> usize {
        let units = utf16_index.min(self.rope.len_utf16_cu());
        self.rope.utf16_cu_to_char(units)
    }

    /// Total length in UTF-16 code units.
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// A slice of the rope as an owned string, clamped to the buffer.
    ///
    /// Copies only the requested range, never the whole rope.
    pub fn slice(&self, range: Range<usize>) -> String {
        let (start, end) = self.clamp(range);
        self.rope.slice(start..end).to_string()
    }

    /// Replace one char range with `text` and return what was removed.
    ///
    /// This is the only mutation primitive; inserts and deletes are built on it.
    /// The range is clamped so a stale index cannot panic.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> String {
        let (start, end) = self.clamp(range);
        let removed = self.rope.slice(start..end).to_string();
        if !removed.is_empty() {
            self.rope.remove(start..end);
        }
        if !text.is_empty() {
            self.rope.insert(start, text);
        }
        removed
    }

    /// Zero-based line number containing a char position (positions past the end map
    /// to the last line).
    pub fn line_of(&self, char_index: usize) -> usize {
        let index = char_index.min(self.rope.len_chars());
        self.rope.char_to_line(index)
    }

    /// Char range of one line's content, excluding its `\n` or `\r\n`.
    pub fn line_content_bounds(&self, line: usize) -> Range<usize> {
        if line >= self.rope.len_lines() {
            let end = self.rope.len_chars();
            return end..end;
        }
        let start = self.rope.line_to_char(line);
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
            if len > 0 && slice.char(len - 1) == '\r' {
                len -= 1;
            }
        }
        start..start + len
    }

    /// Clamp a char range to the buffer and keep it ordered.
    fn clamp(&self, range: Range<usize>) -> (usize, usize) {
        let len = self.rope.len_chars();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        (start, end)
    }
}

impl std::fmt::Display for TextBuffer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.rope.to_string())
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

    #[test]
    fn set_line_ending_changes_style_without_touching_text() {
        let mut buffer = TextBuffer::from_string("a\r\nb\r\n".to_string());
        assert_eq!(buffer.line_ending(), LineEnding::CrLf);
        buffer.set_line_ending(LineEnding::Lf);
        assert_eq!(buffer.line_ending(), LineEnding::Lf);
        assert_eq!(buffer.line(0), "a");
        assert_eq!(buffer.line_count(), 3);
    }

    #[test]
    fn byte_of_char_counts_utf8_bytes() {
        // 'é' is 2 bytes, '世' is 3 bytes.
        let buffer = TextBuffer::from_string("aé世b".to_string());
        assert_eq!(buffer.byte_of_char(0), 0);
        assert_eq!(buffer.byte_of_char(1), 1);
        assert_eq!(buffer.byte_of_char(2), 3);
        assert_eq!(buffer.byte_of_char(3), 6);
        assert_eq!(buffer.byte_of_char(4), 7);
        // Past the end clamps to the total byte length.
        assert_eq!(buffer.byte_of_char(99), 7);
    }
}
