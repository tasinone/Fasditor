//! Undo/redo. Steps store inverse edits (range, removed, inserted) plus the
//! selection before and after, never whole-buffer copies.
//!
//! Coalescing is state-based, not timer-based: a new edit joins the previous step
//! only when it is the same kind, touches a single character, and continues exactly
//! where the previous one ended.

use crate::edit::Change;
use crate::selection::Selection;
use crate::text_buffer::TextBuffer;

/// Maximum stored text (removed + inserted bytes) across all undo steps.
pub const HISTORY_CAP_BYTES: usize = 16 * 1024 * 1024;

/// What sort of edit this was; only like kinds coalesce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Typed characters.
    Typing,
    /// Backspace.
    Backspace,
    /// Forward delete.
    Delete,
    /// Anything else (paste, newline, replace over a selection, ...).
    Other,
}

/// One undoable step: one or more coalesced changes.
#[derive(Debug, Clone)]
struct Step {
    changes: Vec<Change>,
    kind: EditKind,
    before: Selection,
    after: Selection,
    id: u64,
}

impl Step {
    fn text_bytes(&self) -> usize {
        self.changes
            .iter()
            .map(|c| c.removed.len() + c.inserted.len())
            .sum()
    }
}

/// Undo/redo state plus the saved marker used by `is_modified`.
#[derive(Debug)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_id: u64,
    /// Id of the step the next edit may extend, if any.
    open_step: Option<u64>,
    saved_id: u64,
    stored_bytes: usize,
    cap_bytes: usize,
    /// Monotonic counter bumped by every record/undo/redo, including edits
    /// that coalesce into an existing step (whose id does not change). This
    /// is what `revision()` returns; step ids above are for saved-state only.
    rev: u64,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// A fresh history for freshly loaded text, already clean.
    pub fn new() -> Self {
        Self::with_cap(HISTORY_CAP_BYTES)
    }

    fn with_cap(cap_bytes: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            open_step: None,
            saved_id: 0,
            stored_bytes: 0,
            cap_bytes,
            rev: 0,
        }
    }

    /// Record an applied edit with the selections around it.
    pub fn record(&mut self, change: Change, kind: EditKind, before: Selection, after: Selection) {
        self.rev += 1;
        let kind = normalize_kind(kind, &change);
        let joins = self.should_coalesce(&change, kind);
        if joins {
            if let Some(step) = self.undo.last_mut() {
                self.stored_bytes += change.removed.len() + change.inserted.len();
                step.after = after;
                step.changes.push(change);
                self.trim_to_cap();
            }
        } else {
            let id = self.next_id;
            self.next_id += 1;
            self.stored_bytes += change.removed.len() + change.inserted.len();
            self.undo.push(Step {
                changes: vec![change],
                kind,
                before,
                after,
                id,
            });
            self.open_step = Some(id);
            self.trim_to_cap();
        }
        // Any new edit invalidates the redo branch.
        self.redo.clear();
    }

    /// Stop the next edit from joining the current step (cursor moves, focus loss).
    pub fn break_coalescing(&mut self) {
        self.open_step = None;
    }

    /// A token that changes on every recorded edit, undo and redo.
    ///
    /// Used to tell when the buffer changed since some snapshot was taken
    /// (for example the last syntax parse).
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// True when the buffer differs from the last saved or loaded state.
    pub fn is_modified(&self) -> bool {
        self.last_undo_id() != self.saved_id
    }

    /// Mark the current state as saved.
    pub fn mark_saved(&mut self) {
        self.saved_id = self.last_undo_id();
    }

    /// Forget all undo/redo and treat the current buffer text as the
    /// clean loaded state, as if it had just been read from disk (file
    /// revert, or a sister split copy syncing to a just-saved file).
    /// The revision still advances, so snapshots taken against the old
    /// text (syntax parses) are told apart from the new one.
    pub fn reset_clean(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open_step = None;
        self.saved_id = 0;
        self.stored_bytes = 0;
        self.rev += 1;
    }

    /// Mark the current state as differing from disk even when the undo
    /// position matches the saved one (for example the backing file was
    /// deleted or moved to the recycle bin, so the buffer no longer has a
    /// saved form). Uses a sentinel id no real step can reach in practice;
    /// `mark_saved` clears it again.
    pub fn mark_modified(&mut self) {
        self.saved_id = u64::MAX;
    }

    /// Apply the oldest? no: the most recent undo step. Returns the selection to restore.
    pub fn undo(&mut self, buffer: &mut TextBuffer) -> Option<Selection> {
        let step = self.undo.pop()?;
        self.rev += 1;
        for change in step.changes.iter().rev() {
            let start = change.range.start;
            let end = change.end();
            buffer.replace(start..end, &change.removed);
        }
        self.stored_bytes = self.stored_bytes.saturating_sub(step.text_bytes());
        self.open_step = None;
        let selection = step.before;
        self.redo.push(step);
        Some(selection)
    }

    /// Apply the most recent redo step. Returns the selection to restore.
    pub fn redo(&mut self, buffer: &mut TextBuffer) -> Option<Selection> {
        let step = self.redo.pop()?;
        self.rev += 1;
        for change in &step.changes {
            buffer.replace(change.range.clone(), &change.inserted);
        }
        self.stored_bytes += step.text_bytes();
        self.open_step = None;
        let selection = step.after;
        self.undo.push(step);
        self.trim_to_cap();
        Some(selection)
    }

    /// Whether an undo is available.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a redo is available.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn last_undo_id(&self) -> u64 {
        self.undo.last().map(|s| s.id).unwrap_or(0)
    }

    /// Decide whether `change` should extend the open step.
    fn should_coalesce(&self, change: &Change, kind: EditKind) -> bool {
        if kind == EditKind::Other {
            return false;
        }
        if change.inserted.chars().count() > 1 || change.removed.chars().count() > 1 {
            return false;
        }
        if contains_newline(&change.inserted) {
            return false;
        }
        let Some(step) = self.undo.last() else {
            return false;
        };
        if self.open_step != Some(step.id) || step.kind != kind {
            return false;
        }
        let Some(last) = step.changes.last() else {
            return false;
        };
        match kind {
            EditKind::Typing => change.range.start == last.end() && change.removed.is_empty(),
            EditKind::Backspace => change.range.end == last.range.start,
            // A forward delete leaves the caret in place, so the next one starts at
            // the same offset the previous one started at.
            EditKind::Delete => change.range.start == last.range.start,
            EditKind::Other => false,
        }
    }

    /// Drop oldest steps until stored text fits within the cap.
    fn trim_to_cap(&mut self) {
        while self.stored_bytes > self.cap_bytes && !self.undo.is_empty() {
            let removed = self.undo.remove(0);
            self.stored_bytes = self.stored_bytes.saturating_sub(removed.text_bytes());
            if self.open_step == Some(removed.id) {
                self.open_step = None;
            }
        }
    }
}

fn contains_newline(text: &str) -> bool {
    text.contains('\n') || text.contains('\r')
}

fn normalize_kind(kind: EditKind, change: &Change) -> EditKind {
    if contains_newline(&change.inserted) || contains_newline(&change.removed) {
        EditKind::Other
    } else {
        kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;

    fn buffer(text: &str) -> TextBuffer {
        TextBuffer::from_string(text.to_string())
    }

    /// Type one char at `at`, recording it as typing.
    fn type_char(b: &mut TextBuffer, h: &mut History, at: usize, ch: &str) {
        let before = Selection::caret(at);
        let change = edit::insert(b, before, ch).expect("non-empty");
        let after = Selection::caret(change.end());
        h.record(change, EditKind::Typing, before, after);
    }

    #[test]
    fn consecutive_typing_is_one_step() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        type_char(&mut b, &mut h, 1, "b");
        type_char(&mut b, &mut h, 2, "c");
        assert_eq!(b.to_string(), "abc");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "", "one undo removes the whole run");
    }

    #[test]
    fn revision_changes_on_coalesced_typing_and_undo_redo() {
        // Regression: revision used to be the last step id, which does not
        // change while typing coalesces into one step — syntax reparses
        // keyed on it never fired during a typing burst.
        let mut b = buffer("");
        let mut h = History::new();
        let r0 = h.revision();
        type_char(&mut b, &mut h, 0, "a");
        let r1 = h.revision();
        type_char(&mut b, &mut h, 1, "b"); // coalesces into the same step
        let r2 = h.revision();
        assert_ne!(r0, r1);
        assert_ne!(r1, r2, "coalesced typing must still bump the revision");
        h.undo(&mut b);
        let r3 = h.revision();
        h.redo(&mut b);
        let r4 = h.revision();
        assert_ne!(r2, r3);
        assert_ne!(r3, r4);
    }

    #[test]
    fn typing_after_move_starts_new_step() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        h.break_coalescing();
        type_char(&mut b, &mut h, 1, "b");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "a");
    }

    #[test]
    fn newline_is_its_own_step() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        let before = Selection::caret(1);
        let change = edit::insert_newline(&mut b, before);
        let after = Selection::caret(change.end());
        h.record(change, EditKind::Typing, before, after);
        type_char(&mut b, &mut h, 2, "b");
        assert_eq!(b.to_string(), "a\nb");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "a\n");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "a");
    }

    #[test]
    fn consecutive_backspaces_are_one_step() {
        let mut b = buffer("abc");
        let mut h = History::new();
        for _ in 0..3 {
            let sel = Selection::caret(b.len_chars());
            let before = sel;
            let change =
                edit::backspace(&mut b, sel, crate::text::Indent::Spaces(4)).expect("text");
            let after = Selection::caret(change.range.start);
            h.record(change, EditKind::Backspace, before, after);
        }
        assert_eq!(b.to_string(), "");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "abc");
    }

    #[test]
    fn consecutive_deletes_are_one_step() {
        let mut b = buffer("abc");
        let mut h = History::new();
        for _ in 0..3 {
            let sel = Selection::caret(0);
            let before = sel;
            let change = edit::delete(&mut b, sel).expect("text");
            let after = Selection::caret(0);
            h.record(change, EditKind::Delete, before, after);
        }
        assert_eq!(b.to_string(), "");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "abc");
    }

    #[test]
    fn undo_restores_selection() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "x");
        let restored = h.undo(&mut b).expect("step");
        assert_eq!(restored.head(), 0);
    }

    #[test]
    fn undo_back_to_clean_state_clears_modified() {
        let mut b = buffer("ab");
        let mut h = History::new();
        assert!(!h.is_modified());
        let before = Selection::caret(2);
        let change = edit::insert(&mut b, before, "c").expect("insert");
        let after = Selection::caret(change.end());
        h.record(change, EditKind::Typing, before, after);
        assert!(h.is_modified());
        h.undo(&mut b);
        assert!(!h.is_modified(), "undo to loaded text is clean");
        h.redo(&mut b);
        assert!(h.is_modified());
    }

    #[test]
    fn mark_saved_clears_modified() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        assert!(h.is_modified());
        h.mark_saved();
        assert!(!h.is_modified());
    }

    #[test]
    fn mark_modified_sticks_until_saved() {
        let mut b = buffer("ab");
        let mut h = History::new();
        assert!(!h.is_modified());
        h.mark_modified();
        assert!(h.is_modified(), "forced modified on a clean buffer");
        type_char(&mut b, &mut h, 2, "c");
        h.undo(&mut b);
        assert!(
            h.is_modified(),
            "undoing back to the start does not clear forced modified"
        );
        h.mark_saved();
        assert!(!h.is_modified());
    }

    #[test]
    fn reset_clean_forgets_history_and_marks_clean() {
        let mut b = buffer("ab");
        let mut h = History::new();
        type_char(&mut b, &mut h, 2, "c");
        h.mark_modified();
        assert!(h.is_modified());
        let revision_before = h.revision();
        h.reset_clean();
        assert!(!h.is_modified(), "reloaded text is the clean state");
        assert!(!h.can_undo() && !h.can_redo(), "old history is gone");
        assert!(
            h.revision() > revision_before,
            "revision advances so stale snapshots miss"
        );
        // Editing after the reset starts a fresh history whose undo
        // lands back on the clean state.
        type_char(&mut b, &mut h, 3, "d");
        assert!(h.is_modified());
        h.undo(&mut b);
        assert!(!h.is_modified(), "undo to the reloaded text is clean");
    }

    #[test]
    fn redo_is_cleared_by_new_edit() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        type_char(&mut b, &mut h, 1, "b");
        h.undo(&mut b);
        assert!(h.can_redo());
        h.break_coalescing();
        type_char(&mut b, &mut h, 1, "z");
        assert!(!h.can_redo(), "a new edit drops the redo branch");
    }

    #[test]
    fn redo_applies_in_order() {
        let mut b = buffer("");
        let mut h = History::new();
        type_char(&mut b, &mut h, 0, "a");
        type_char(&mut b, &mut h, 1, "b");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "");
        h.redo(&mut b);
        assert_eq!(b.to_string(), "ab");
    }

    #[test]
    fn history_cap_drops_oldest_steps() {
        let mut b = buffer("");
        // Tiny cap: three one-byte steps fit, the fourth forces one out.
        let mut h = History::with_cap(3);
        for ch in ["a", "b", "c", "d"] {
            let at = b.len_chars();
            type_char(&mut b, &mut h, at, ch);
            h.break_coalescing();
        }
        assert_eq!(b.to_string(), "abcd");
        // The oldest step ('a') was dropped, so at most 3 undos are possible.
        let mut undos = 0;
        while h.undo(&mut b).is_some() {
            undos += 1;
        }
        assert_eq!(undos, 3);
        assert_eq!(b.to_string(), "a");
    }

    #[test]
    fn backspace_across_lines_undoes_as_one_step() {
        let mut b = buffer("ab\ncd");
        let mut h = History::new();
        // Caret at the start of line 2 (index 3) joins the two lines.
        let sel = Selection::caret(3);
        let change = edit::backspace(&mut b, sel, crate::text::Indent::Spaces(4)).expect("newline");
        assert_eq!(b.to_string(), "abcd");
        let after = Selection::caret(change.range.start);
        h.record(change, EditKind::Backspace, sel, after);
        h.undo(&mut b);
        assert_eq!(b.to_string(), "ab\ncd");
    }

    #[test]
    fn delete_then_undo_removes_multibyte_correctly() {
        let mut b = buffer("aé世");
        let mut h = History::new();
        let sel = Selection::caret(1);
        let before = sel;
        let change = edit::delete(&mut b, sel).expect("char");
        let after = Selection::caret(1);
        h.record(change, EditKind::Delete, before, after);
        assert_eq!(b.to_string(), "a世");
        h.undo(&mut b);
        assert_eq!(b.to_string(), "aé世");
    }
}
