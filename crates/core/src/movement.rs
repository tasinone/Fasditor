//! Caret movement. Every function returns a new `Selection` and takes `extend`
//! (Shift held). None of these mutate the buffer.
//!
//! All positions are char offsets, and `\r\n` counts as one unit: no movement ever
//! stops between a `\r` and the `\n` that follows it.

use crate::selection::Selection;
use crate::text::{CharClass, classify};
use crate::text_buffer::TextBuffer;

/// One logical position step to the left.
pub fn left(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let head = if !extend && !selection.is_empty() {
        // A plain Left with a selection collapses to its left edge.
        selection.range().start
    } else {
        prev_position(buffer, selection.head())
    };
    Selection::raw(if extend { selection.anchor() } else { head }, head, None)
}

/// One logical position step to the right.
pub fn right(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let head = if !extend && !selection.is_empty() {
        // A plain Right with a selection collapses to its right edge.
        selection.range().end
    } else {
        next_position(buffer, selection.head())
    };
    Selection::raw(if extend { selection.anchor() } else { head }, head, None)
}

/// Move up one line, restoring the goal column on a shorter line.
pub fn up(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    vertical(buffer, selection, extend, -1)
}

/// Move down one line, restoring the goal column on a shorter line.
pub fn down(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    vertical(buffer, selection, extend, 1)
}

/// Page up by `rows` lines.
pub fn page_up(buffer: &TextBuffer, selection: Selection, extend: bool, rows: usize) -> Selection {
    vertical_by(buffer, selection, extend, -(rows as isize))
}

/// Page down by `rows` lines.
pub fn page_down(
    buffer: &TextBuffer,
    selection: Selection,
    extend: bool,
    rows: usize,
) -> Selection {
    vertical_by(buffer, selection, extend, rows as isize)
}

/// Smart Home: first non-blank character, then column 0 on a second press.
pub fn line_start(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let line = buffer.line_of(selection.head());
    let bounds = buffer.line_content_bounds(line);
    let first_non_blank = indent_end(buffer, bounds.start, bounds.end);
    let target = if selection.head() != first_non_blank {
        first_non_blank
    } else {
        bounds.start
    };
    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        None,
    )
}

/// End of the current line's content (before any `\n` or `\r\n`).
pub fn line_end(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let line = buffer.line_of(selection.head());
    let target = buffer.line_content_bounds(line).end;
    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        None,
    )
}

/// Start of the document.
pub fn document_start(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let _ = buffer;
    Selection::raw(if extend { selection.anchor() } else { 0 }, 0, None)
}

/// End of the document.
pub fn document_end(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let target = buffer.len_chars();
    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        None,
    )
}

/// Select everything.
pub fn select_all(buffer: &TextBuffer, selection: Selection, _extend: bool) -> Selection {
    let _ = selection;
    Selection::new(0, buffer.len_chars())
}

/// Move left to the start of the previous word, skipping whitespace.
pub fn word_left(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let target = if !extend && !selection.is_empty() {
        selection.range().start
    } else {
        word_boundary_left(buffer, selection.head())
    };
    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        None,
    )
}

/// Move right to the end of the next word, skipping whitespace.
pub fn word_right(buffer: &TextBuffer, selection: Selection, extend: bool) -> Selection {
    let target = if !extend && !selection.is_empty() {
        selection.range().end
    } else {
        word_boundary_right(buffer, selection.head())
    };
    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        None,
    )
}

/// The position one step left, treating CRLF as a single unit.
pub(crate) fn prev_position(buffer: &TextBuffer, head: usize) -> usize {
    if head == 0 {
        return 0;
    }
    let mut index = head - 1;
    // If we landed on the '\n' of a CRLF, step over the '\r' too.
    if buffer.char_at(index) == Some('\n') && index > 0 && buffer.char_at(index - 1) == Some('\r') {
        index -= 1;
    }
    index
}

/// The position one step right, treating CRLF as a single unit.
pub(crate) fn next_position(buffer: &TextBuffer, head: usize) -> usize {
    let len = buffer.len_chars();
    if head >= len {
        return len;
    }
    if buffer.char_at(head) == Some('\r') && buffer.char_at(head + 1) == Some('\n') {
        return head + 2;
    }
    head + 1
}

/// First non-blank char in a range, or the range start if there is none.
fn indent_end(buffer: &TextBuffer, start: usize, end: usize) -> usize {
    let mut index = start;
    while index < end {
        match buffer.char_at(index) {
            Some(' ') | Some('\t') => index += 1,
            _ => break,
        }
    }
    index
}

fn vertical(buffer: &TextBuffer, selection: Selection, extend: bool, delta: isize) -> Selection {
    vertical_by(buffer, selection, extend, delta)
}

fn vertical_by(buffer: &TextBuffer, selection: Selection, extend: bool, delta: isize) -> Selection {
    let line = buffer.line_of(selection.head());
    let last_line = buffer.line_count().saturating_sub(1);
    let target_line = line as isize + delta;
    let target_line = target_line.clamp(0, last_line as isize) as usize;

    // Keep the goal column stable across a run of vertical moves.
    let goal = selection
        .goal_column()
        .unwrap_or_else(|| display_column(buffer, selection.head()));
    let bounds = buffer.line_content_bounds(target_line);
    let target = position_at_column(bounds.start, bounds.end, goal);

    Selection::raw(
        if extend { selection.anchor() } else { target },
        target,
        Some(goal),
    )
}

/// The char offset within a line matching a display column, clamped to the line end.
fn position_at_column(start: usize, end: usize, column: usize) -> usize {
    let mut index = start;
    let mut col = 0;
    while index < end && col < column {
        index += 1;
        col += 1;
    }
    index
}

/// A caret's display column, counting chars from the start of its line.
fn display_column(buffer: &TextBuffer, head: usize) -> usize {
    let line = buffer.line_of(head);
    head.saturating_sub(buffer.line_content_bounds(line).start)
}

fn word_boundary_left(buffer: &TextBuffer, head: usize) -> usize {
    let mut index = head;
    // Skip whitespace to the left.
    while index > 0 {
        let prev = prev_position(buffer, index);
        if classify(buffer.char_at(prev).unwrap_or(' ')) == CharClass::Whitespace {
            index = prev;
        } else {
            break;
        }
    }
    // Then swallow one run of the same class.
    if index > 0 {
        let class = classify(buffer.char_at(prev_position(buffer, index)).unwrap_or(' '));
        while index > 0 {
            let prev = prev_position(buffer, index);
            let ch = buffer.char_at(prev).unwrap_or(' ');
            if classify(ch) == class && class != CharClass::Whitespace {
                index = prev;
            } else {
                break;
            }
        }
    }
    index
}

fn word_boundary_right(buffer: &TextBuffer, head: usize) -> usize {
    let len = buffer.len_chars();
    let mut index = head;
    // Skip whitespace to the right.
    while index < len {
        let ch = buffer.char_at(index).unwrap_or(' ');
        if classify(ch) == CharClass::Whitespace {
            index = next_position(buffer, index);
        } else {
            break;
        }
    }
    // Then swallow one run of the same class.
    if index < len {
        let class = classify(buffer.char_at(index).unwrap_or(' '));
        while index < len {
            let ch = buffer.char_at(index).unwrap_or(' ');
            if classify(ch) == class && class != CharClass::Whitespace {
                index = next_position(buffer, index);
            } else {
                break;
            }
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str) -> TextBuffer {
        TextBuffer::from_string(text.to_string())
    }

    #[test]
    fn left_and_right_respect_crlf() {
        // "ab\r\ncd": chars a b \r \n c d
        let b = buffer("ab\r\ncd");
        let s = Selection::caret(5); // between c and d
        assert_eq!(left(&b, s, false).head(), 4);
        // From 'c' (index 4) moving left jumps over the whole CRLF.
        assert_eq!(left(&b, Selection::caret(4), false).head(), 2);
        assert_eq!(right(&b, Selection::caret(2), false).head(), 4);
    }

    #[test]
    fn left_right_collapse_selection() {
        let b = buffer("hello");
        let s = Selection::new(4, 1);
        assert_eq!(left(&b, s, false).head(), 1);
        assert_eq!(right(&b, s, false).head(), 4);
    }

    #[test]
    fn extend_keeps_anchor() {
        let b = buffer("hello");
        let s = right(&b, Selection::caret(0), true);
        assert_eq!(s.anchor(), 0);
        assert_eq!(s.head(), 1);
    }

    #[test]
    fn goal_column_survives_short_line() {
        // "long line\nx\nlonger"
        let b = buffer("long line\nx\nlonger");
        let s = Selection::caret(8); // column 8 of the first line
        let down1 = down(&b, s, false);
        assert_eq!(down1.head(), 11); // clamped to end of "x"
        assert_eq!(down1.goal_column(), Some(8));
        let down2 = down(&b, down1, false);
        assert_eq!(down2.head(), 18); // column 8 of the third line
    }

    #[test]
    fn smart_home_toggles() {
        let b = buffer("    indented");
        let s = line_start(&b, Selection::caret(8), false);
        assert_eq!(s.head(), 4);
        let again = line_start(&b, s, false);
        assert_eq!(again.head(), 0);
    }

    #[test]
    fn line_end_stops_before_crlf() {
        let b = buffer("ab\r\ncd");
        assert_eq!(line_end(&b, Selection::caret(1), false).head(), 2);
    }

    #[test]
    fn document_bounds() {
        let b = buffer("abc");
        assert_eq!(document_start(&b, Selection::caret(2), false).head(), 0);
        assert_eq!(document_end(&b, Selection::caret(1), false).head(), 3);
    }

    #[test]
    fn word_movement_skips_whitespace_and_punctuation() {
        let b = buffer("foo.bar baz");
        // From the start, one word right lands after "foo".
        let after_foo = word_right(&b, Selection::caret(0), false);
        assert_eq!(after_foo.head(), 3);
        // A run of non-space punctuation is its own word, so the dot stops first.
        let after_dot = word_right(&b, after_foo, false);
        assert_eq!(after_dot.head(), 4);
        let after_bar = word_right(&b, after_dot, false);
        assert_eq!(after_bar.head(), 7);
        assert_eq!(word_left(&b, after_bar, false).head(), 4);
        // From after the dot, word-left stops after "foo" (the dot is its own word).
        assert_eq!(word_left(&b, after_dot, false).head(), 3);
    }

    #[test]
    fn word_movement_handles_unicode() {
        let b = buffer("héllo 世界");
        assert_eq!(word_right(&b, Selection::caret(0), false).head(), 5);
        assert_eq!(word_left(&b, Selection::caret(8), false).head(), 6);
    }

    #[test]
    fn page_moves_by_rows() {
        let b = buffer("1\n2\n3\n4\n5");
        let s = page_down(&b, Selection::caret(0), false, 2);
        assert_eq!(b.line_of(s.head()), 2);
        let up = page_up(&b, s, false, 5);
        assert_eq!(up.head(), 0);
    }
}
