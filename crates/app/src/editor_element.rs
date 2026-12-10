//! Custom element that paints the editor: gutter, visible lines, selection,
//! active-line highlight and the caret.
//!
//! Each frame first extracts the visible rows as owned data (releasing the borrow on
//! the app context), then shapes and paints them. Only visible lines are shaped, and
//! shaping goes through GPUI's line cache, so scrolling reuses shaped text and an edit
//! only re-shapes the lines whose text changed. Nothing scales with file size.

use gpui::{
    App, Bounds, ContentMask, Element, ElementId, ElementInputHandler, Entity, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, ShapedLine, SharedString, Style, TextAlign, TextRun,
    Window, fill, point, px, relative, size,
};

use crate::editor::{CARET_WIDTH, Editor, EditorStateView, LINE_HEIGHT, TEXT_PADDING, char_width};
use crate::theme_tmp::{
    ACTIVE_LINE, CURSOR, EDITOR, LINE_NUMBER, LINE_NUMBER_ACTIVE, SELECTION, TEXT,
};

pub struct EditorElement {
    editor: Entity<Editor>,
}

impl EditorElement {
    pub fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

/// Which part of a row the selection covers.
enum SelectionPart {
    /// Char columns `start..end` within this line.
    Within(usize, usize),
    /// The selection runs past this line's end and includes its line break.
    PastEnd,
}

/// One visible row, fully owned so painting needs no borrow of the document.
struct Row {
    number: String,
    text: String,
    is_active: bool,
    caret_col: Option<usize>,
    selection: Option<SelectionPart>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.editor.update(cx, |editor, _cx| {
            editor.viewport = (width, height);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        window.paint_quad(fill(bounds, EDITOR));

        // Font information is window-only, so gather it before touching the editor.
        let mut text_style = window.text_style();
        text_style.color = TEXT.into();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let font = text_style.font();

        // Extract this frame's rows as owned data, then drop the borrow on `cx`.
        let (rows, gutter, scroll_x) = {
            let editor = self.editor.read(cx);
            let EditorStateView::Ready(state, document) = editor.state() else {
                return;
            };
            let line_count = document.buffer.line_count();
            let last_line = line_count.saturating_sub(1);
            let caret_line = document.buffer.line_of(document.selection.head());
            let caret_empty = document.selection.is_empty();
            let selection = document.selection.range();
            let rows_visible =
                ((f32::from(bounds.size.height) / LINE_HEIGHT).ceil() as usize).max(1);

            let mut rows = Vec::with_capacity(rows_visible);
            for offset in 0..rows_visible {
                let line = state.scroll_line + offset;
                if line > last_line {
                    break;
                }
                let content = document.buffer.line_content_bounds(line);
                let text = document.buffer.slice(content.clone());

                let caret_col = if line == caret_line {
                    Some(document.selection.head().saturating_sub(content.start))
                } else {
                    None
                };

                let selection_part = if selection.is_empty() {
                    None
                } else {
                    let start = selection.start.max(content.start);
                    let end = selection.end.min(content.end);
                    if start < end {
                        Some(SelectionPart::Within(
                            start - content.start,
                            end - content.start,
                        ))
                    } else if selection.start <= content.end
                        && selection.end > content.end
                        && line + 1 < line_count
                    {
                        Some(SelectionPart::PastEnd)
                    } else {
                        None
                    }
                };

                rows.push(Row {
                    number: (line + 1).to_string(),
                    text,
                    is_active: line == caret_line && caret_empty,
                    caret_col,
                    selection: selection_part,
                });
            }

            let digits = line_count.to_string().len().max(2);
            let gutter = px(digits as f32 * char_width() + TEXT_PADDING * 2.0);
            (rows, gutter, state.scroll_x)
        };

        let text_left = bounds.left() + gutter + px(TEXT_PADDING);
        let scroll_x = px(scroll_x);

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (row_index, row) in rows.iter().enumerate() {
                let top = bounds.top() + px(row_index as f32 * LINE_HEIGHT);

                if row.is_active {
                    let band = Bounds::new(
                        point(bounds.left(), top),
                        size(bounds.size.width, px(LINE_HEIGHT)),
                    );
                    window.paint_quad(fill(band, ACTIVE_LINE));
                }

                // Line number, right aligned inside the gutter.
                let number_runs = [TextRun {
                    len: row.number.len(),
                    font: font.clone(),
                    color: if row.is_active {
                        LINE_NUMBER_ACTIVE.into()
                    } else {
                        LINE_NUMBER.into()
                    },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let shaped_number = window.text_system().shape_line(
                    SharedString::from(row.number.clone()),
                    font_size,
                    &number_runs,
                    None,
                );
                let number_x = bounds.left() + gutter - px(TEXT_PADDING) - shaped_number.width();
                shaped_number
                    .paint(
                        point(number_x, top),
                        px(LINE_HEIGHT),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();

                // The line's text.
                let text_runs = [TextRun {
                    len: row.text.len(),
                    font: font.clone(),
                    color: TEXT.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }];
                let shaped = window.text_system().shape_line(
                    SharedString::from(row.text.clone()),
                    font_size,
                    &text_runs,
                    None,
                );

                if let Some(part) = &row.selection {
                    let rect = match part {
                        SelectionPart::Within(start, end) => {
                            let x0 = shaped.x_for_index(byte_index_for_char(&row.text, *start));
                            let x1 = shaped.x_for_index(byte_index_for_char(&row.text, *end));
                            Some((x0, (x1 - x0).max(px(0.))))
                        }
                        // A selected line break: one space-width past the last glyph.
                        SelectionPart::PastEnd => Some((shaped.width(), px(char_width()))),
                    };
                    if let Some((x, width)) = rect {
                        let shifted = Bounds::new(
                            point(text_left + x - scroll_x, top),
                            size(width, px(LINE_HEIGHT)),
                        );
                        window.paint_quad(fill(shifted, SELECTION));
                    }
                }

                shaped
                    .paint(
                        point(text_left - scroll_x, top),
                        px(LINE_HEIGHT),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();

                // Caret: a 2 px bar at the head's column.
                if let Some(col) = row.caret_col {
                    let x = text_left + shaped.x_for_index(byte_index_for_char(&row.text, col))
                        - scroll_x;
                    let caret = Bounds::new(point(x, top), size(px(CARET_WIDTH), px(LINE_HEIGHT)));
                    window.paint_quad(fill(caret, CURSOR));
                }
            }
        });
    }
}

/// Byte offset for the `chars`-th char of `text`.
fn byte_index_for_char(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Kept for the shaping helpers' type inference.
#[allow(dead_code)]
fn _assert_shaped(_: &ShapedLine) {}
