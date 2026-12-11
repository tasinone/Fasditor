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

/// Adjust `current` so the caret at `caret_px` (content coordinates, where
/// `text_x0` is the on-screen x of column 0 before scrolling) sits inside the
/// viewport with `margin_px` to spare.
///
/// The current offset is first clamped to the content overflow. If the caret is
/// within the margin of the right edge, the offset moves just enough to restore
/// the margin; symmetrically for the left edge. The final clamp allows
/// `margin_px + caret_width` beyond the plain overflow: without that, a caret at
/// the very end of the longest line would be parked exactly at the right edge
/// and clipped invisible.
pub fn scroll_x_for_caret(
    current: f32,
    caret_px: f32,
    text_x0: f32,
    viewport_width: f32,
    margin_px: f32,
    caret_width: f32,
    content_px: f32,
) -> f32 {
    let overflow = max_scroll_x(content_px, viewport_width);
    let clamped = clamp_scroll_x(current, content_px, viewport_width);
    if !caret_px.is_finite() {
        return clamped;
    }
    let mut scroll_x = clamped;
    if caret_px + caret_width > scroll_x + viewport_width - margin_px {
        scroll_x = caret_px + caret_width + margin_px - viewport_width;
    } else if caret_px < scroll_x + text_x0 + margin_px {
        scroll_x = caret_px - margin_px - text_x0;
    }
    scroll_x.clamp(0.0, overflow + margin_px + caret_width)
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

    // Caret geometry shared by the tests below: text starts at x=40, the viewport
    // is 900 px wide, and the caret keeps a 25 px margin (2 px caret bar).
    const TEXT_X0: f32 = 40.0;
    const WIDTH: f32 = 900.0;
    const MARGIN: f32 = 25.0;
    const CARET_W: f32 = 2.0;

    fn adjust(current: f32, caret_px: f32, content_px: f32) -> f32 {
        scroll_x_for_caret(
            current, caret_px, TEXT_X0, WIDTH, MARGIN, CARET_W, content_px,
        )
    }

    #[test]
    fn caret_inside_the_view_keeps_the_offset() {
        assert_eq!(adjust(100.0, 300.0, 2500.0), 100.0);
    }

    #[test]
    fn caret_past_the_right_margin_scrolls_just_enough() {
        // Caret screen x would be 890; the margin line is at 900-25=875.
        let scroll_x = adjust(0.0, 890.0, 2500.0);
        assert_eq!(scroll_x, 17.0);
        assert_eq!(890.0 - scroll_x, WIDTH - MARGIN - CARET_W);
    }

    #[test]
    fn caret_past_the_left_margin_scrolls_back() {
        // Left margin line is at scroll 500 + 40 + 25 = 565; caret at 560 is past it.
        let scroll_x = adjust(500.0, 560.0, 2500.0);
        assert_eq!(scroll_x, 495.0);
        assert_eq!(560.0 - scroll_x, TEXT_X0 + MARGIN);
    }

    #[test]
    fn caret_at_the_content_end_stays_visible() {
        // End of the longest line: plain overflow (1600) would park the caret at
        // screen x=900, clipped. The caret adjustment may exceed it by margin+bar.
        let scroll_x = adjust(0.0, 2500.0, 2500.0);
        assert_eq!(scroll_x, 1627.0);
        assert_eq!(2500.0 - scroll_x, WIDTH - MARGIN - CARET_W);
    }

    #[test]
    fn caret_inside_fitting_content_never_scrolls() {
        assert_eq!(adjust(0.0, 300.0, 300.0), 0.0);
        assert_eq!(adjust(0.0, 100.0, 300.0), 0.0);
    }

    #[test]
    fn stale_offset_past_overflow_clamps_back() {
        // Offset way past the content, caret comfortably inside after clamping.
        assert_eq!(adjust(9999.0, 1700.0, 2500.0), 1600.0);
    }

    #[test]
    fn non_finite_caret_keeps_the_clamped_offset() {
        assert_eq!(adjust(100.0, f32::NAN, 2500.0), 100.0);
    }
}
