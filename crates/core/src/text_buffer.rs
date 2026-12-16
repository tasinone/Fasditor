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

    /// Char index for a byte offset, clamped to a char boundary at or below
    /// `byte_index`.
    pub fn char_of_byte(&self, byte_index: usize) -> usize {
        let index = byte_index.min(self.rope.len_bytes());
        self.rope.byte_to_char(index)
    }

    /// Total length in UTF-8 bytes.
    pub fn byte_len(&self) -> usize {
        self.rope.len_bytes()
    }

    /// UTF-8 bytes from `byte` to the end of the rope chunk holding it, or an
    /// empty slice past the end. Lets tree-sitter parse straight from the rope
    /// without copying the file into one contiguous string.
    pub fn bytes_from(&self, byte: usize) -> &[u8] {
        if byte >= self.rope.len_bytes() {
            return &[];
        }
        let (chunk, chunk_start, _, _) = self.rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - chunk_start..]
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

    /// Char length of the longest line, excluding its line ending.
    ///
    /// One pass over the rope's text chunks (no per-line rope indexing), used
    /// for the horizontal scroll maximum whenever an edit moves the revision.
    pub fn longest_line_chars(&self) -> usize {
        let mut longest = 0usize;
        let mut current = 0usize;
        let mut after_cr = false;
        for chunk in self.rope.chunks() {
            for ch in chunk.chars() {
                if after_cr {
                    after_cr = false;
                    if ch == '\n' {
                        continue;
                    }
                }
                if is_line_break(ch) {
                    longest = longest.max(current);
                    current = 0;
                    after_cr = ch == '\r';
                } else {
                    current += 1;
                }
            }
        }
        longest.max(current)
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

/// One foldable block: lines `start_line + 1 ..= end_line` are hidden when
/// folded; the start line itself stays visible (with the toggle arrow).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
}

/// Ropey's line breaks: LF, CRLF (one break), CR, VT, FF, NEL, LS and PS.
pub fn is_line_break(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// Indentation-based fold ranges for a buffer: a non-blank line starts a
/// fold when the following lines are blank or more indented, and the fold
/// hides them up to the last more-indented line. Trailing blank lines stay
/// visible, as does the first dedented line (usually a closing brace).
/// Tabs count as 4 columns, spaces as 1, which preserves ordering for both
/// space- and tab-indented files.
///
/// One sequential pass over the rope's text chunks with a stack of open fold
/// starts: a fold closes at the next non-blank line whose indent is not deeper
/// (or at EOF) and ends at the last non-blank line before it. This replaced an
/// O(lines²) scan that also allocated a String per line, and ran on every edit.
pub fn fold_ranges(buffer: &TextBuffer) -> Vec<FoldRange> {
    let mut stack: Vec<(usize, usize)> = Vec::new(); // (indent width, start line)
    let mut folds = Vec::new();
    let mut last_nonblank: Option<usize> = None;
    let close = |stack: &mut Vec<(usize, usize)>,
                 folds: &mut Vec<FoldRange>,
                 indent: Option<usize>,
                 last_nonblank: Option<usize>| {
        while let Some(&(open_indent, start)) = stack.last() {
            if indent.is_some_and(|width| open_indent < width) {
                break;
            }
            stack.pop();
            if let Some(end) = last_nonblank
                && end > start
            {
                folds.push(FoldRange {
                    start_line: start,
                    end_line: end,
                });
            }
        }
    };
    let mut line_index = 0usize;
    let mut indent = 0usize;
    let mut leading = true;
    let mut blank = true;
    let mut after_cr = false;
    for chunk in buffer.rope.chunks() {
        for ch in chunk.chars() {
            if after_cr {
                after_cr = false;
                if ch == '\n' {
                    continue;
                }
            }
            if is_line_break(ch) {
                if !blank {
                    close(&mut stack, &mut folds, Some(indent), last_nonblank);
                    stack.push((indent, line_index));
                    last_nonblank = Some(line_index);
                }
                line_index += 1;
                indent = 0;
                leading = true;
                blank = true;
                after_cr = ch == '\r';
                continue;
            }
            if leading {
                match ch {
                    ' ' => indent += 1,
                    '\t' => indent += 4,
                    _ => leading = false,
                }
            }
            if !ch.is_whitespace() {
                blank = false;
            }
        }
    }
    if !blank {
        close(&mut stack, &mut folds, Some(indent), last_nonblank);
        stack.push((indent, line_index));
        last_nonblank = Some(line_index);
    }
    close(&mut stack, &mut folds, None, last_nonblank);
    folds.sort_by_key(|fold| fold.start_line);
    folds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folds_of(text: &str) -> Vec<(usize, usize)> {
        fold_ranges(&TextBuffer::from_string(text.to_string()))
            .iter()
            .map(|range| (range.start_line, range.end_line))
            .collect()
    }

    #[test]
    fn folds_nested_indented_blocks() {
        let text = "fn main() {\n    if x {\n        a();\n        while y {\n            b();\n        }\n    }\n    done();\n}\n";
        // Outer fold hides through done(); (its closing brace stays visible),
        // inner folds end before their own closing brace line.
        assert_eq!(folds_of(text), vec![(0, 7), (1, 5), (3, 4)]);
    }

    #[test]
    fn folds_include_inner_blanks_but_not_trailing_blanks() {
        let text = "a {\n  b\n\n  c\n\n\nd\n";
        assert_eq!(folds_of(text), vec![(0, 3)]);
    }

    #[test]
    fn longest_line_chars_ignores_line_endings() {
        let buffer = TextBuffer::from_string("ab\nlonger line\r\n🎲x\n".to_string());
        assert_eq!(buffer.longest_line_chars(), 11); // "longer line"
        assert_eq!(
            TextBuffer::from_string(String::new()).longest_line_chars(),
            0
        );
        // A trailing newline does not add an empty longest line.
        assert_eq!(
            TextBuffer::from_string("abc\n".to_string()).longest_line_chars(),
            3
        );
    }

    #[test]
    fn folds_none_for_flat_or_single_lines() {
        assert_eq!(folds_of(""), Vec::<(usize, usize)>::new());
        assert_eq!(folds_of("one\ntwo\nthree\n"), Vec::<(usize, usize)>::new());
        // A longer line after a same-indent line is not a block.
        assert_eq!(folds_of("a\nlonger line\n"), Vec::<(usize, usize)>::new());
    }

    #[test]
    fn folds_work_with_tab_indentation() {
        let text = "\ta\n\t\tb\nc\n";
        assert_eq!(folds_of(text), vec![(0, 1)]);
    }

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

    #[test]
    fn byte_access_round_trips_multi_byte_text() {
        let buffer = TextBuffer::from_string("aé世b".to_string());
        assert_eq!(buffer.byte_len(), 7);
        assert_eq!(buffer.char_of_byte(3), 2);
        assert_eq!(buffer.char_of_byte(6), 3);
        assert_eq!(buffer.char_of_byte(99), 4);
        // Bytes from a boundary continue across rope chunks without loss.
        let mut rebuilt = Vec::new();
        let mut at = 0usize;
        while at < buffer.byte_len() {
            let chunk = buffer.bytes_from(at);
            assert!(!chunk.is_empty());
            rebuilt.extend_from_slice(chunk);
            at += chunk.len();
        }
        assert_eq!(rebuilt, "aé世b".as_bytes());
        assert!(buffer.bytes_from(99).is_empty());
    }
}
