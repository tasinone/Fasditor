//! Editing operations. `TextBuffer::replace` is the only mutation; everything here
//! builds on it and reports what changed so history can invert it.

use std::ops::Range;

use crate::selection::Selection;
use crate::text::Indent;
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

/// Delete the selection, or one unit left of the caret. Inside a line's
/// leading whitespace, an empty caret steps back one indentation level instead
/// of one character.
pub fn backspace(buffer: &mut TextBuffer, selection: Selection, indent: Indent) -> Option<Change> {
    let range = if selection.is_empty() {
        let head = selection.head();
        if head == 0 {
            return None;
        }
        match indentation_start(buffer, head, indent) {
            Some(start) => start..head,
            None => crate::movement::prev_position(buffer, head)..head,
        }
    } else {
        selection.range()
    };
    Some(replace(buffer, range, ""))
}

/// Start of the indentation unit to remove before `head`, when the text from
/// the line start to `head` is all spaces/tabs. Tabs remove one tab; spaces
/// snap back to the previous indent-width column.
fn indentation_start(buffer: &TextBuffer, head: usize, indent: Indent) -> Option<usize> {
    let line = buffer.line_of(head);
    let line_start = buffer.line_content_bounds(line).start;
    if head <= line_start {
        return None;
    }
    let prefix = buffer.slice(line_start..head);
    if !prefix.chars().all(|ch| ch == ' ' || ch == '\t') {
        return None;
    }
    match indent {
        Indent::Tabs => prefix.ends_with('\t').then_some(head - 1),
        Indent::Spaces(width) => {
            let width = usize::from(width).max(1);
            let mut columns = 0usize;
            let mut offsets = Vec::with_capacity(prefix.len() + 1);
            offsets.push((0usize, 0usize));
            let mut chars = 0usize;
            for ch in prefix.chars() {
                columns = if ch == '\t' {
                    (columns / width + 1) * width
                } else {
                    columns + 1
                };
                chars += 1;
                offsets.push((columns, chars));
            }
            if columns == 0 {
                return None;
            }
            let target = ((columns - 1) / width) * width;
            let offset = offsets
                .iter()
                .find(|(column, _)| *column >= target)
                .map(|(_, offset)| *offset)?;
            let start = line_start + offset;
            (start < head).then_some(start)
        }
    }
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

/// Indent with Tab: a caret inserts one indent unit at the caret; a selection
/// adds one unit at the start of every line it touches. Returns the change and
/// the selection to restore after it (same text, shifted by the added units).
pub fn indent(
    buffer: &mut TextBuffer,
    selection: Selection,
    indent: Indent,
) -> (Change, Selection) {
    if selection.is_empty() {
        let change = replace(buffer, selection.range(), indent.unit());
        let after = Selection::caret(change.end());
        return (change, after);
    }
    // Invariant: shift_lines only returns None when unindenting removes nothing
    // from every touched line; adding always inserts the unit, so Some holds.
    match shift_lines(buffer, selection, indent, true) {
        Some(result) => result,
        None => {
            let change = replace(buffer, selection.range(), "");
            (change, selection)
        }
    }
}

/// Remove one indent level from the start of every line the selection touches
/// (for a caret, its line). `None` when no touched line has anything to remove.
pub fn unindent(
    buffer: &mut TextBuffer,
    selection: Selection,
    indent: Indent,
) -> Option<(Change, Selection)> {
    shift_lines(buffer, selection, indent, false)
}

/// Add one unit to (or remove one unit from) the start of each touched line,
/// replacing the touched slice in a single edit so undo is one step.
fn shift_lines(
    buffer: &mut TextBuffer,
    selection: Selection,
    indent: Indent,
    adding: bool,
) -> Option<(Change, Selection)> {
    let range = selection.range();
    let first_line = buffer.line_of(range.start);
    let mut last_line = buffer.line_of(range.end);
    // A selection ending exactly at a line start does not touch that line.
    if last_line > first_line && buffer.line_content_bounds(last_line).start == range.end {
        last_line -= 1;
    }
    let start = buffer.line_content_bounds(first_line).start;
    let end = buffer.line_content_bounds(last_line).end;

    let unit = indent.unit();
    let unit_len = unit.chars().count() as isize;
    let mut out = String::new();
    // (line start char offset, signed chars added on that line), for remapping
    // the selection endpoints onto the same text after the edit.
    let mut deltas: Vec<(usize, isize)> = Vec::new();
    for line in first_line..=last_line {
        let bounds = buffer.line_content_bounds(line);
        let content = buffer.slice(bounds.clone());
        if adding {
            out.push_str(unit);
            out.push_str(&content);
            deltas.push((bounds.start, unit_len));
        } else {
            // The removable prefix is spaces/tabs only, so chars == bytes.
            let remove = removable_prefix(&content, indent);
            out.push_str(&content[remove..]);
            deltas.push((bounds.start, -(remove as isize)));
        }
        if line < last_line {
            let next_start = buffer.line_content_bounds(line + 1).start;
            out.push_str(&buffer.slice(bounds.end..next_start));
        }
    }
    if !adding && deltas.iter().all(|(_, delta)| *delta == 0) {
        return None;
    }

    let map_pos = |pos: usize| -> usize {
        let mut delta: isize = 0;
        for &(line_start, line_delta) in &deltas {
            if adding {
                if pos >= line_start {
                    delta += line_delta;
                }
            } else if pos > line_start {
                // Never remove more than the distance from the line start, so a
                // caret inside the removed prefix lands at the line start.
                delta += line_delta.max(-((pos - line_start) as isize));
            }
        }
        (pos as isize + delta).max(0) as usize
    };
    let after = Selection::new(map_pos(selection.anchor()), map_pos(selection.head()));

    let change = replace(buffer, start..end, &out);
    Some((change, after))
}

/// How many leading chars of `content` one unindent level removes.
fn removable_prefix(content: &str, indent: Indent) -> usize {
    match indent {
        Indent::Tabs => usize::from(content.starts_with('\t')),
        Indent::Spaces(width) => content
            .chars()
            .take_while(|ch| *ch == ' ')
            .count()
            .min(width as usize),
    }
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
        assert!(backspace(&mut b, Selection::caret(0), Indent::Spaces(4)).is_none());
        assert_eq!(b.to_string(), "abc");
    }

    #[test]
    fn backspace_removes_whole_crlf() {
        let mut b = buffer("a\r\nb");
        // Caret at 'b' (index 3) deletes the whole CRLF in one press.
        backspace(&mut b, Selection::caret(3), Indent::Spaces(4));
        assert_eq!(b.to_string(), "ab");
    }

    #[test]
    fn backspace_with_selection_deletes_selection() {
        let mut b = buffer("abcdef");
        backspace(&mut b, Selection::new(1, 4), Indent::Spaces(4));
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
        assert!(backspace(&mut b, Selection::caret(0), Indent::Spaces(4)).is_none());
        assert!(delete(&mut b, Selection::caret(0)).is_none());
        assert!(delete_word_left(&mut b, Selection::caret(0)).is_none());
        assert!(delete_word_right(&mut b, Selection::caret(0)).is_none());
    }

    #[test]
    fn caret_indent_inserts_one_unit() {
        let mut b = buffer("ab");
        let (_, after) = indent(&mut b, Selection::caret(1), Indent::Spaces(2));
        assert_eq!(b.to_string(), "a  b");
        assert_eq!(after, Selection::caret(3));

        let mut b = buffer("ab");
        let (_, after) = indent(&mut b, Selection::caret(1), Indent::Tabs);
        assert_eq!(b.to_string(), "a\tb");
        assert_eq!(after, Selection::caret(2));
    }

    #[test]
    fn indent_selection_shifts_both_ends() {
        let mut b = buffer("ab\ncd");
        let (_, after) = indent(&mut b, Selection::new(0, 2), Indent::Spaces(4));
        assert_eq!(b.to_string(), "    ab\ncd");
        assert_eq!(after, Selection::new(4, 6));
    }

    #[test]
    fn indent_multi_line_skips_line_at_selection_end() {
        // Selection 0..4 covers "a\nb\n"; it ends at the start of line 3, which
        // must not be indented.
        let mut b = buffer("a\nb\nc");
        let (_, after) = indent(&mut b, Selection::new(0, 4), Indent::Spaces(2));
        assert_eq!(b.to_string(), "  a\n  b\nc");
        assert_eq!(after, Selection::new(2, 8));

        // Reversed selection keeps its orientation.
        let mut b = buffer("ab");
        let (_, after) = indent(&mut b, Selection::new(2, 0), Indent::Spaces(2));
        assert_eq!(b.to_string(), "  ab");
        assert_eq!(after, Selection::new(4, 2));
    }

    #[test]
    fn unindent_removes_one_level_per_line() {
        let mut b = buffer("    a\n  b");
        let (_, after) =
            unindent(&mut b, Selection::new(0, 9), Indent::Spaces(4)).expect("removes");
        assert_eq!(b.to_string(), "a\nb");
        assert_eq!(after, Selection::new(0, 3));

        let mut b = buffer("\ta\n\t\tb");
        unindent(&mut b, Selection::new(0, 5), Indent::Tabs).expect("removes");
        assert_eq!(b.to_string(), "a\n\tb");
    }

    #[test]
    fn unindent_removes_partial_level_and_clamps_caret() {
        // Only 3 leading spaces with a width of 4: all 3 go.
        let mut b = buffer("   a");
        let (_, after) = unindent(&mut b, Selection::caret(4), Indent::Spaces(4)).expect("removes");
        assert_eq!(b.to_string(), "a");
        assert_eq!(after, Selection::caret(1));

        // Caret inside the removed prefix lands at the line start.
        let mut b = buffer("    ab");
        let (_, after) = unindent(&mut b, Selection::caret(2), Indent::Spaces(4)).expect("removes");
        assert_eq!(b.to_string(), "ab");
        assert_eq!(after, Selection::caret(0));
    }

    #[test]
    fn backspace_steps_through_spaces_by_indent_width() {
        let mut b = buffer("        code");
        let change = backspace(&mut b, Selection::caret(8), Indent::Spaces(4)).expect("spaces");
        assert_eq!(b.to_string(), "    code");
        assert_eq!(change.range, 4..8);
        let change = backspace(&mut b, Selection::caret(4), Indent::Spaces(4)).expect("spaces");
        assert_eq!(b.to_string(), "code");
        assert_eq!(change.range, 0..4);

        // Mid-indent snaps back to the previous tab stop (only spaces before
        // the caret are removed; spaces after it stay).
        let mut b = buffer("        code");
        backspace(&mut b, Selection::caret(6), Indent::Spaces(4));
        assert_eq!(b.to_string(), "      code");

        // Fewer spaces than one level remove just those spaces.
        let mut b = buffer("   code");
        backspace(&mut b, Selection::caret(3), Indent::Spaces(4));
        assert_eq!(b.to_string(), "code");

        // Indent width 2 steps 4 spaces as two levels.
        let mut b = buffer("    code");
        backspace(&mut b, Selection::caret(4), Indent::Spaces(2));
        assert_eq!(b.to_string(), "  code");
        backspace(&mut b, Selection::caret(2), Indent::Spaces(2));
        assert_eq!(b.to_string(), "code");
    }

    #[test]
    fn backspace_removes_one_tab_in_tab_indentation() {
        let mut b = buffer("\t\tcode");
        backspace(&mut b, Selection::caret(2), Indent::Tabs);
        assert_eq!(b.to_string(), "\tcode");
        backspace(&mut b, Selection::caret(1), Indent::Tabs);
        assert_eq!(b.to_string(), "code");
    }

    #[test]
    fn backspace_after_code_still_deletes_one_char() {
        let mut b = buffer("    code");
        backspace(&mut b, Selection::caret(5), Indent::Spaces(4));
        assert_eq!(b.to_string(), "    ode");

        // At the start of a line it joins with the previous line as before.
        let mut b = buffer("ab\ncd");
        backspace(&mut b, Selection::caret(3), Indent::Spaces(4));
        assert_eq!(b.to_string(), "abcd");
    }

    #[test]
    fn unindent_without_indent_is_none() {
        let mut b = buffer("a\nb");
        assert!(unindent(&mut b, Selection::new(0, 3), Indent::Spaces(2)).is_none());
        assert_eq!(b.to_string(), "a\nb");

        // A tab line does not unindent under a spaces style.
        let mut b = buffer("\ta");
        assert!(unindent(&mut b, Selection::caret(2), Indent::Spaces(4)).is_none());
        assert_eq!(b.to_string(), "\ta");
    }
}
