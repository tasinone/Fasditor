//! Selection state: an anchor, a head, and the vertical goal column.

/// A caret position plus the other end of the selection.
///
/// Offsets are char offsets into the buffer. `head` is where the caret is drawn;
/// `anchor` is where the selection started, so dragging up/left is representable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    anchor: usize,
    head: usize,
    /// Display column to restore on the next vertical move; cleared by any other move.
    goal_column: Option<usize>,
}

impl Selection {
    /// A caret with no selection.
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
            goal_column: None,
        }
    }

    /// A selection dragged from `anchor` to `head` (either side may be larger).
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal_column: None,
        }
    }

    /// Build from raw parts, including the goal column (used by movement
    /// code in core and by the app's wrapped vertical movement).
    pub fn raw(anchor: usize, head: usize, goal_column: Option<usize>) -> Self {
        Self {
            anchor,
            head,
            goal_column,
        }
    }

    /// The end that follows the caret.
    pub fn head(&self) -> usize {
        self.head
    }

    /// The end that stays put when extending.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// True when nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Ordered char range covered by the selection.
    pub fn range(&self) -> std::ops::Range<usize> {
        let start = self.anchor.min(self.head);
        let end = self.anchor.max(self.head);
        start..end
    }

    /// The remembered display column, if the last move was vertical.
    pub fn goal_column(&self) -> Option<usize> {
        self.goal_column
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_is_empty() {
        let s = Selection::caret(5);
        assert!(s.is_empty());
        assert_eq!(s.range(), 5..5);
        assert_eq!(s.goal_column(), None);
    }

    #[test]
    fn range_is_ordered_either_way() {
        assert_eq!(Selection::new(2, 7).range(), 2..7);
        assert_eq!(Selection::new(7, 2).range(), 2..7);
    }

    #[test]
    fn backwards_selection_keeps_head_at_start_side() {
        let s = Selection::new(7, 2);
        assert_eq!(s.head(), 2);
        assert_eq!(s.anchor(), 7);
        assert!(!s.is_empty());
    }
}
