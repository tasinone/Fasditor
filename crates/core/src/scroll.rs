//! Horizontal scroll clamping, kept here so it can be unit-tested without a window.

/// Clamp a desired horizontal offset to the legal range for the given geometry.
///
/// The offset may never go negative and may never exceed the amount of content that
/// is actually off-screen: when the longest visible line fits, the only legal offset
/// is `0`, so a line that fits can never cause sideways scrolling.
pub fn clamp_scroll_x(scroll_x: f32, longest_visible_line: f32, viewport_width: f32) -> f32 {
    if !scroll_x.is_finite() {
        return 0.0;
    }
    let overflow = (longest_visible_line - viewport_width).max(0.0);
    scroll_x.clamp(0.0, overflow)
}

/// The largest legal `scroll_x`, used after a resize to drop any dead space.
pub fn max_scroll_x(longest_visible_line: f32, viewport_width: f32) -> f32 {
    (longest_visible_line - viewport_width).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_fits_never_scrolls() {
        // Caret forced a scroll of 40 px, but the line is narrower than the viewport.
        assert_eq!(clamp_scroll_x(40.0, 300.0, 500.0), 0.0);
    }

    #[test]
    fn negative_offsets_clamp_to_zero() {
        assert_eq!(clamp_scroll_x(-12.0, 900.0, 500.0), 0.0);
    }

    #[test]
    fn offsets_within_overflow_are_kept() {
        assert_eq!(clamp_scroll_x(120.0, 900.0, 500.0), 120.0);
    }

    #[test]
    fn offsets_past_the_overflow_clamp_to_the_overflow() {
        assert_eq!(clamp_scroll_x(999.0, 900.0, 500.0), 400.0);
    }

    #[test]
    fn exact_fit_and_one_pixel_over() {
        assert_eq!(clamp_scroll_x(5.0, 500.0, 500.0), 0.0);
        assert_eq!(clamp_scroll_x(5.0, 501.0, 500.0), 1.0);
    }

    #[test]
    fn widening_the_window_reclaims_the_offset() {
        // A 200 px offset was legal at 500 px wide; the same content fits at 900 px.
        let before = clamp_scroll_x(200.0, 700.0, 500.0);
        assert_eq!(before, 200.0);
        let after = clamp_scroll_x(before, 700.0, 900.0);
        assert_eq!(after, 0.0);
    }

    #[test]
    fn non_finite_offsets_are_rejected() {
        assert_eq!(clamp_scroll_x(f32::NAN, 900.0, 500.0), 0.0);
        assert_eq!(clamp_scroll_x(f32::INFINITY, 900.0, 500.0), 0.0);
    }

    #[test]
    fn max_helper_matches_the_clamp() {
        assert_eq!(max_scroll_x(300.0, 500.0), 0.0);
        assert_eq!(max_scroll_x(900.0, 500.0), 400.0);
    }
}
