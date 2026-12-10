//! Editing operations. `TextBuffer::replace` is the only mutation; everything here
//! builds on it and reports what changed so history can invert it.

use std::ops::Range;

use crate::selection::Selection;
use crate::text_buffer::TextBuffer;

/// One applied edit: where it happened, what it removed, and what it inserted.
///
/// Keeping the removed text is what makes undo possible without buffer copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Char range that was replaced, in the buffer as it was before the edit.
    pub range: Range<usize>,
    /// Text that was there before.
    pub removed: String,
    /// Text that replaced it.
    pub inserted: String,
}

impl Change {
    /// The caret position just after the inserted text.
    pub fn end(&self) -> usize {
        self.range.start + self.inserted.chars().count()
    }

    /// Char range the inserted text now occupies.
    pub fn inserted_range(&self) -> Range<usize> {
        self.range.start..self.end()
    }
}

/// Replace a char range with literal text.
pub fn replace(buffer: &mut TextBuffer, range: Range<usize>, text: &str) -> Change {
    let removed = buffer.replace(range.clone(), text);
    Change {
        range,
        removed,
        inserted: text.to_string(),
    }
}

/// Insert text at the selection, replacing any selection. `None` if `text` is empty.
pub fn insert(buffer: &mut TextBuffer, selection: Selection, text: &str) -> Option<Change> {
    if text.is_empty() {
        return None;
    }
    Some(replace(buffer, selection.range(), text))
}

/// Insert the buffer's dominant line ending, replacing any selection.
pub fn insert_newline(buffer: &mut TextBuffer, selection: Selection) -> Change {
    let ending = buffer.line_ending().as_str();
    replace(buffer, selection.range(), ending)
}

/// Delete the selection, or one unit left of the caret.
pub fn backspace(buffer: &mut TextBuffer, selection: Selection) -> Option<Change> {
    let range = if selection.is_empty() {
        let head = selection.head();
        if head == 0 {
            return None;
        }
        crate::movement::prev_position(buffer, head)..head
    } else {
        selection.range()
    };
    Some(replace(buffer, range, ""))
}

/// Delete the selection, or one unit right of the caret.
pub fn delete(buffer: &mut TextBuffer, selection: Selection) -> Option<Change> {
    let range = if selection.is_empty() {
        let head = selection.head();
        if head >= buffer.len_chars() {
            return None;
        }
        head..crate::movement::next_position(buffer, head)
    } else {
        selection.range()
    };
    Some(replace(buffer, range, ""))
}

/// Delete from the caret to the start of the previous word (or the selection).
pub fn delete_word_left(buffer: &mut TextBuffer, selection: Selection) -> Option<Change> {
    let range = if selection.is_empty() {
        let head = selection.head();
        if head == 0 {
            return None;
        }
        let target = crate::movement::word_left(buffer, selection, false).head();
        if target == head {
            return None;
        }
        target..head
    } else {
        selection.range()
    };
    Some(replace(buffer, range, ""))
}

/// Delete from the caret to the end of the next word (or the selection).
pub fn delete_word_right(buffer: &mut TextBuffer, selection: Selection) -> Option<Change> {
    let range = if selection.is_empty() {
        let head = selection.head();
        if head >= buffer.len_chars() {
            return None;
        }
        let target = crate::movement::word_right(buffer, selection, false).head();
        if target == head {
            return None;
        }
        head..target
    } else {
        selection.range()
    };
    Some(replace(buffer, range, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str) -> TextBuffer {
        TextBuffer::from_string(text.to_string())
    }

    #[test]
    fn insert_replaces_selection() {
        let mut b = buffer("hello");
        let change = insert(&mut b, Selection::new(1, 4), "i").expect("non-empty insert");
        assert_eq!(b.to_string(), "hio");
        assert_eq!(change.removed, "ell");
        assert_eq!(change.inserted, "i");
        assert_eq!(change.end(), 2);
    }

    #[test]
    fn insert_empty_text_is_none() {
        let mut b = buffer("abc");
        assert!(insert(&mut b, Selection::caret(1), "").is_none());
        assert_eq!(b.to_string(), "abc");
    }

    #[test]
    fn newline_uses_dominant_crlf() {
        let mut b = buffer("a\r\nb\r\nc\r\n");
        insert_newline(&mut b, Selection::caret(1));
        assert_eq!(b.to_string(), "a\r\n\r\nb\r\nc\r\n");
    }

    #[test]
    fn newline_uses_lf() {
        let mut b = buffer("ab");
        insert_newline(&mut b, Selection::caret(1));
        assert_eq!(b.to_string(), "a\nb");
    }

    #[test]
    fn backspace_at_start_is_none() {
        let mut b = buffer("abc");
        assert!(backspace(&mut b, Selection::caret(0)).is_none());
        assert_eq!(b.to_string(), "abc");
    }

    #[test]
    fn backspace_removes_whole_crlf() {
        let mut b = buffer("a\r\nb");
        // Caret at 'b' (index 3) deletes the whole CRLF in one press.
        backspace(&mut b, Selection::caret(3));
        assert_eq!(b.to_string(), "ab");
    }

    #[test]
    fn backspace_with_selection_deletes_selection() {
        let mut b = buffer("abcdef");
        backspace(&mut b, Selection::new(1, 4));
        assert_eq!(b.to_string(), "aef");
    }

    #[test]
    fn delete_at_end_is_none() {
        let mut b = buffer("abc");
        assert!(delete(&mut b, Selection::caret(3)).is_none());
    }

    #[test]
    fn delete_removes_multibyte_char() {
        let mut b = buffer("aé世");
        let change = delete(&mut b, Selection::caret(1)).expect("char to delete");
        assert_eq!(change.removed, "é");
        assert_eq!(b.to_string(), "a世");
    }

    #[test]
    fn delete_word_left_and_right() {
        let mut b = buffer("foo bar baz");
        // Caret at the end (11): delete the last word, leaving the space before it.
        delete_word_left(&mut b, Selection::caret(11));
        assert_eq!(b.to_string(), "foo bar ");

        // From the start of a word this removes the previous word plus the space
        // that trailed it, matching VS Code's delete-word-left.
        let mut b = buffer("foo bar baz");
        delete_word_left(&mut b, Selection::caret(8));
        assert_eq!(b.to_string(), "foo baz");

        let mut b = buffer("foo bar baz");
        // Caret at 3 (end of "foo"): delete " bar".
        delete_word_right(&mut b, Selection::caret(3));
        assert_eq!(b.to_string(), "foo baz");
    }

    #[test]
    fn empty_buffer_deletes_are_noops() {
        let mut b = buffer("");
        assert!(backspace(&mut b, Selection::caret(0)).is_none());
        assert!(delete(&mut b, Selection::caret(0)).is_none());
        assert!(delete_word_left(&mut b, Selection::caret(0)).is_none());
        assert!(delete_word_right(&mut b, Selection::caret(0)).is_none());
    }
}
