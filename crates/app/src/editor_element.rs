//! Custom element that paints the editor: gutter, visible lines, selection,
//! active-line highlight and the caret.
//!
//! Only the lines inside the viewport are shaped, and shaped lines are cached per
//! (text hash, font size) so idle repaints do no shaping at all and an edit only
//! re-shapes the lines whose text actually changed. The gutter is fixed on the left:
//! text, selection and caret are clipped to the area to its right, and the gutter
//! background plus numbers are painted last so scrolled text can never show through.

use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, Corners, Element, ElementId, ElementInputHandler, Entity,
    GlobalElementId, InspectorElementId, LayoutId, PathBuilder, Pixels, SharedString, Style,
    TextAlign, TextRun, Window, fill, point, px, relative, size,
};

use crate::editor::{
    CARET_WIDTH, Editor, EditorStateView, SCROLLBAR_THICKNESS, ScrollbarKind, TEXT_PADDING,
    line_height_for, line_key,
};

pub struct EditorElement {
    editor: Entity<Editor>,
    /// Which group (column) this element paints.
    group: usize,
}

impl EditorElement {
    pub fn new(editor: Entity<Editor>, group: usize) -> Self {
        Self { editor, group }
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
    /// Cache key for the shaped line.
    key: u64,
    number: String,
    text: String,
    /// Highlight segments covering `text`: (byte length, syntax kind);
    /// `None` is unhighlighted base text. Empty for a plain line.
    runs: Vec<(usize, Option<fasditor_core::SyntaxKey>)>,
    is_active: bool,
    caret_col: Option<usize>,
    selection: Option<SelectionPart>,
    /// Find-match segments on this line: (start col, end col, is current).
    search: Vec<(usize, usize, bool)>,
    /// Fold chevron for this row when the gutter is hovered: `Some(true)`
    /// expanded (down), `Some(false)` folded (right), `None` no chevron.
    fold_arrow: Option<bool>,
    /// Char columns where indentation guide lines are drawn.
    indent_guides: Vec<usize>,
    /// Inline color literals painted as background swatches.
    colors: Vec<fasditor_core::ColorLiteral>,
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
        let group = self.group;
        self.editor.update(cx, |editor, _cx| {
            editor.on_resize(width, height, group);
            editor.refresh_scrollbar_longest(group);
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
        // Only the active group's element takes text input; inactive
        // columns just paint. Clicking one focuses it (group switch in
        // the root mouse-down), which moves the handler on re-render.
        if self.editor.read(cx).active_group() == self.group {
            let focus_handle = self.editor.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.editor.clone()),
                cx,
            );
        }

        let theme = self.editor.read(cx).theme.clone();
        let ui = theme.ui;
        let editor_bg = crate::theme::to_rgba(ui.editor);
        let text_color = crate::theme::to_rgba(ui.text);
        let active_line = crate::theme::to_rgba(ui.active_line);
        let selection_color = crate::theme::to_rgba(ui.selection);
        let search_match = crate::theme::to_rgba(ui.search_match);
        let search_match_active = crate::theme::to_rgba(ui.search_match_active);
        let cursor_color = crate::theme::to_rgba(ui.cursor);
        let line_number = crate::theme::to_rgba(ui.line_number);
        let line_number_active = crate::theme::to_rgba(ui.line_number_active);
        let indent_guide = line_number.alpha(0.4);

        window.paint_quad(fill(bounds, editor_bg));

        let mut text_style = window.text_style();
        text_style.color = text_color.into();
        // Shape at the editor's current (zoomed) font size, not the window
        // text style: GPUI's default is rems(1) = 16px, while the measured
        // advance, gutter width and caret scroll math all assume the size
        // the user picked. Shaping at any other size silently desyncs the
        // painted caret from the scroll logic, growing with the column.
        let editor_font_size = self.editor.read(cx).font_size;
        let font_size = px(editor_font_size);
        let line_height = line_height_for(editor_font_size);
        let mut font = text_style.font();

        let advance = self.editor.read(cx).advance();
        let font_family = self.editor.read(cx).font.family.clone();
        font.family = font_family;
        let mouse_position = window.mouse_position();
        let rows_visible = ((f32::from(bounds.size.height) / line_height).ceil() as usize).max(1);
        let group = self.group;
        let spans = self.editor.update(cx, |editor, _| {
            editor.visible_highlight_spans(group, rows_visible)
        });

        // Extract this frame's rows as owned data, then drop the borrow on `cx`.
        let (rows, gutter, scroll_x, font_error, has_folds) = {
            let editor = self.editor.read(cx);
            let font_error = editor.font.error.clone();
            // Find highlights belong to the active document only; other
            // columns paint plain (their matches would be foreign offsets).
            let (search_matches, search_current) = if editor.active_group() == self.group {
                editor.search_matches_for_paint()
            } else {
                (Arc::new(Vec::new()), None)
            };
            let EditorStateView::Ready(state, document) = editor.state_for(self.group) else {
                return;
            };
            let line_count = document.buffer().line_count();
            // Per-group gutter width and hover: chevrons paint only while
            // THIS column's gutter is hovered.
            let gutter_w = editor.gutter_width_for(self.group, line_count);
            let gutter_hovered = {
                let mx = f32::from(mouse_position.x);
                let my = f32::from(mouse_position.y);
                mx >= f32::from(bounds.left())
                    && mx < f32::from(bounds.left()) + gutter_w
                    && my >= f32::from(bounds.top())
                    && my < f32::from(bounds.bottom())
            };
            // Caret and active-line highlight paint only in the active
            // group (one caret in the window, VS Code style).
            let is_active_group = editor.active_group() == self.group;
            // When folds exist the gutter reserves a chevron slot to the
            // RIGHT of the numbers; numbers must end before that slot.
            let has_folds = !document.folds.is_empty();
            let last_line = line_count.saturating_sub(1);
            let caret_line = document.buffer().line_of(document.selection.head());
            let caret_empty = document.selection.is_empty();
            let selection = document.selection.range();
            // Matches overlapping the visible window, picked once so each row
            // only scans matches that can land on it.
            let search_window: Vec<(usize, std::ops::Range<usize>)> = {
                let lo_line = state.scroll_line.min(last_line);
                let hi_line = (state.scroll_line + rows_visible - 1).min(last_line);
                let lo = document.buffer().line_content_bounds(lo_line).start;
                let hi = document.buffer().line_content_bounds(hi_line).end;
                search_matches
                    .iter()
                    .enumerate()
                    .filter(|(_, range)| range.end > lo && range.start < hi)
                    .map(|(index, range)| (index, range.clone()))
                    .collect()
            };

            // Rows are visual segments: with wrap on, one logical line can
            // take several rows (only its first carries the line number);
            // with wrap off there is exactly one segment per line.
            let wrap = editor.word_wrap();
            let max_chars = if wrap {
                editor.wrap_max_chars_at(self.group, line_count, f32::from(bounds.size.width))
            } else {
                0
            };
            let mut rows = Vec::with_capacity(rows_visible);
            let mut indents: Vec<IndentState> = Vec::with_capacity(rows_visible);
            let mut line = state.scroll_line.min(last_line);
            let mut seg = state.scroll_seg;
            while rows.len() < rows_visible && line <= last_line {
                if document.is_hidden_line(line) {
                    line += 1;
                    seg = 0;
                    continue;
                }
                let content = document.buffer().line_content_bounds(line);
                let text = document.buffer().slice(content.clone());
                // Highlight runs for the whole logical line (byte lengths,
                // clamped to char boundaries of the actual line text);
                // each segment slices its share below.
                let runs = crate::highlight::line_runs(
                    &spans,
                    &text,
                    document.buffer().byte_of_char(content.start),
                );
                let segments: Vec<std::ops::Range<usize>> = if wrap {
                    fasditor_core::wrap_line_ranges(&text, max_chars)
                } else {
                    std::iter::once(0..text.len()).collect()
                };
                let continuation_columns = if wrap {
                    indentation(&text, document.indent()).columns
                } else {
                    0
                };
                let last_seg = segments.len() - 1;
                let first_seg = seg.min(last_seg);
                let head_col = document.selection.head().saturating_sub(content.start);
                let mut seg_start_char = 0usize;
                for (seg_idx, range) in segments.iter().enumerate().skip(first_seg) {
                    if rows.len() >= rows_visible {
                        break;
                    }
                    let seg_text = text[range.clone()].to_string();
                    let seg_char_len = seg_text.chars().count();
                    let seg_end_char = seg_start_char + seg_char_len;
                    // Global (buffer char) range of this segment.
                    let g_start = content.start + seg_start_char;
                    let g_end = content.start + seg_end_char;

                    let caret_col = if line == caret_line
                        && is_active_group
                        && ((seg_start_char..seg_end_char).contains(&head_col)
                            || (seg_idx == last_seg && head_col == seg_end_char))
                    {
                        Some(head_col - seg_start_char)
                    } else {
                        None
                    };

                    let selection_part = if selection.is_empty() {
                        None
                    } else {
                        let start = selection.start.max(g_start);
                        let end = selection.end.min(g_end);
                        if start < end {
                            Some(SelectionPart::Within(start - g_start, end - g_start))
                        } else if seg_idx == last_seg
                            && selection.start <= g_end
                            && selection.end > g_end
                            && line + 1 < line_count
                        {
                            Some(SelectionPart::PastEnd)
                        } else {
                            None
                        }
                    };

                    let seg_runs = slice_runs(&runs, range.start, range.end);
                    let colors = fasditor_core::find_color_literals(&seg_text);

                    // Find-match segments overlapping this segment, as char cols.
                    let mut search = Vec::new();
                    for (index, match_range) in &search_window {
                        let start = match_range.start.max(g_start);
                        let end = match_range.end.min(g_end);
                        if start < end {
                            search.push((
                                start - g_start,
                                end - g_start,
                                search_current == Some(*index),
                            ));
                        }
                    }

                    // Chevrons live on a fold's first row and paint only
                    // while the gutter is hovered.
                    let fold_arrow = if seg_idx == 0 && gutter_hovered {
                        document
                            .fold_end_at(line)
                            .map(|_| !document.folded.contains(&line))
                    } else {
                        None
                    };
                    indents.push(if seg_idx == 0 {
                        indentation(&seg_text, document.indent())
                    } else {
                        IndentState {
                            columns: continuation_columns,
                            blank: false,
                            guides: Vec::new(),
                        }
                    });

                    rows.push(Row {
                        key: line_key(&seg_text, f32::from(font_size), &seg_runs),
                        number: if seg_idx == 0 {
                            (line + 1).to_string()
                        } else {
                            String::new()
                        },
                        text: seg_text,
                        runs: seg_runs,
                        is_active: line == caret_line && caret_empty && is_active_group,
                        caret_col,
                        selection: selection_part,
                        search,
                        fold_arrow,
                        indent_guides: Vec::new(),
                        colors,
                    });
                    seg_start_char = seg_end_char;
                }
                line += 1;
                seg = 0;
            }
            fill_blank_guides(&mut indents, document.indent());
            for (row, indent) in rows.iter_mut().zip(indents) {
                row.indent_guides = indent.guides;
            }

            (
                rows,
                px(gutter_w),
                if wrap { 0.0 } else { state.scroll_x },
                font_error,
                has_folds,
            )
        };
        // Cache shaped lines so an idle repaint shapes nothing. Only the rows
        // on screen are kept, so holding a key in a long session cannot grow
        // the cache with a shaped line for every intermediate draft.
        let shaped_lines: Vec<gpui::ShapedLine> = {
            let mut old_cache = std::mem::take(
                &mut self
                    .editor
                    .update(cx, |editor, _| std::mem::take(&mut editor.line_cache)),
            );
            let mut cache: std::collections::HashMap<u64, gpui::ShapedLine> =
                std::collections::HashMap::with_capacity(rows.len());
            let mut shaped = Vec::with_capacity(rows.len());
            for row in &rows {
                let line = if let Some(line) = old_cache.remove(&row.key) {
                    line
                } else if let Some(line) = cache.get(&row.key) {
                    line.clone()
                } else {
                    shape_row(row, &theme, &font, font_size, text_color, window)
                };
                cache.insert(row.key, line.clone());
                shaped.push(line);
            }
            self.editor
                .update(cx, |editor, _| editor.line_cache = cache);
            shaped
        };

        let text_left = bounds.left() + gutter + px(TEXT_PADDING);
        let scroll_x = px(scroll_x);
        // Text viewport: everything to the right of the gutter.
        let text_bounds = Bounds::new(
            point(bounds.left() + gutter, bounds.top()),
            size(bounds.size.width - gutter, bounds.size.height),
        );

        // Pass 1: background + active line + selection + text + caret, clipped to the
        // text area so nothing can cross under the gutter.
        window.with_content_mask(
            Some(ContentMask {
                bounds: text_bounds,
            }),
            |window| {
                for (row_index, (row, shaped)) in rows.iter().zip(shaped_lines.iter()).enumerate() {
                    let top = bounds.top() + px(row_index as f32 * line_height);

                    if row.is_active {
                        // Start at the text edge (where column 0 and
                        // the caret sit), not the gutter edge —
                        // otherwise the band pokes past the text start
                        // and overlaps the caret's position.
                        let band = Bounds::new(
                            point(text_left, top),
                            size(text_bounds.size.width - px(TEXT_PADDING), px(line_height)),
                        );
                        window.paint_quad(fill(band, active_line));
                    }

                    let char_count = row.text.chars().count();
                    for &column in &row.indent_guides {
                        let offset = if column <= char_count {
                            shaped.x_for_index(byte_index_for_char(&row.text, column))
                        } else {
                            shaped.width() + px((column - char_count) as f32 * advance)
                        };
                        let x = text_left + offset - scroll_x;
                        let guide = Bounds::new(point(x, top), size(px(1.0), px(line_height)));
                        window.paint_quad(fill(guide, indent_guide));
                    }

                    for literal in &row.colors {
                        let x0 = shaped.x_for_index(literal.start);
                        let x1 = shaped.x_for_index(literal.end);
                        if x1 > x0 {
                            let swatch = Bounds::new(
                                point(text_left + x0 - scroll_x - px(1.5), top + px(1.0)),
                                size((x1 - x0) + px(3.0), px(line_height - 2.0)),
                            );
                            window.paint_quad(
                                fill(swatch, crate::theme::to_rgba(literal.color))
                                    .corner_radii(Corners::all(px(2.5))),
                            );
                        }
                    }

                    for (start, end, is_current) in &row.search {
                        let x0 = shaped.x_for_index(byte_index_for_char(&row.text, *start));
                        let x1 = shaped.x_for_index(byte_index_for_char(&row.text, *end));
                        let band = Bounds::new(
                            point(text_left + x0 - scroll_x, top),
                            size((x1 - x0).max(px(0.)), px(line_height)),
                        );
                        window.paint_quad(fill(
                            band,
                            if *is_current {
                                search_match_active
                            } else {
                                search_match
                            },
                        ));
                    }

                    if let Some(part) = &row.selection {
                        let rect = match part {
                            SelectionPart::Within(start, end) => {
                                let x0 = shaped.x_for_index(byte_index_for_char(&row.text, *start));
                                let x1 = shaped.x_for_index(byte_index_for_char(&row.text, *end));
                                Some((x0, (x1 - x0).max(px(0.))))
                            }
                            SelectionPart::PastEnd => Some((shaped.width(), px(advance))),
                        };
                        if let Some((x, width)) = rect {
                            let shifted = Bounds::new(
                                point(text_left + x - scroll_x, top),
                                size(width, px(line_height)),
                            );
                            window.paint_quad(fill(shifted, selection_color));
                        }
                    }

                    shaped
                        .paint(
                            point(text_left - scroll_x, top),
                            px(line_height),
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();

                    if let Some(col) = row.caret_col {
                        let x = text_left + shaped.x_for_index(byte_index_for_char(&row.text, col))
                            - scroll_x;
                        let caret =
                            Bounds::new(point(x, top), size(px(CARET_WIDTH), px(line_height)));
                        window.paint_quad(fill(caret, cursor_color));
                    }
                }
            },
        );

        // Pass 2: gutter background and numbers, drawn last and on top.
        let gutter_bounds = Bounds::new(bounds.origin, size(gutter, bounds.size.height));
        window.paint_quad(fill(gutter_bounds, editor_bg));
        window.with_content_mask(
            Some(ContentMask {
                bounds: gutter_bounds,
            }),
            |window| {
                for (row_index, row) in rows.iter().enumerate() {
                    let top = bounds.top() + px(row_index as f32 * line_height);
                    if let Some(expanded) = row.fold_arrow {
                        paint_chevron(
                            window,
                            bounds.left() + gutter - px(17.0),
                            top,
                            line_height,
                            expanded,
                            line_number,
                        );
                    }
                    let number_runs = [TextRun {
                        len: row.number.len(),
                        font: font.clone(),
                        color: if row.is_active {
                            line_number_active.into()
                        } else {
                            line_number.into()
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
                    let number_right = bounds.left() + gutter
                        - px(TEXT_PADDING)
                        - if has_folds { px(16.0) } else { px(0.0) };
                    let number_x = number_right - shaped_number.width();
                    shaped_number
                        .paint(
                            point(number_x, top),
                            px(line_height),
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
            },
        );

        // A font failure is never silently hidden: it is reported in the status line.
        if let Some(message) = font_error {
            let notice_runs = [TextRun {
                len: message.len(),
                font: font.clone(),
                color: line_number_active.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let shaped = window.text_system().shape_line(
                SharedString::from(message),
                font_size,
                &notice_runs,
                None,
            );
            shaped
                .paint(
                    point(
                        bounds.left() + px(TEXT_PADDING),
                        bounds.bottom() - px(line_height),
                    ),
                    px(line_height),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
        }

        // Pass 3: auto-hide scrollbar thumbs, painted last so nothing
        // shows through them. A bar draws while it is woken (scrolling)
        // or hovered, and only where the content overflows.
        let scrollbar_editor = self.editor.read(cx);
        let geometry = scrollbar_editor.editor_scrollbar_geometry(self.group);
        let hover = scrollbar_editor.scrollbar_hover_kind();
        let paint_thumb = |window: &mut Window, thumb_bounds: Bounds<Pixels>, hovered: bool| {
            let alpha = if hovered { 0.7 } else { 0.45 };
            let mut quad = fill(thumb_bounds, line_number.alpha(alpha));
            quad.corner_radii = Corners::all(px(3.0));
            window.paint_quad(quad);
        };
        if (scrollbar_editor.scrollbar_visible(ScrollbarKind::EditorV(self.group))
            || hover == Some(ScrollbarKind::EditorV(self.group)))
            && let Some((offset, len)) = geometry.vertical
        {
            paint_thumb(
                window,
                Bounds::new(
                    point(
                        bounds.right() - px(SCROLLBAR_THICKNESS) - px(1.0),
                        bounds.top() + px(offset),
                    ),
                    size(px(SCROLLBAR_THICKNESS), px(len)),
                ),
                hover == Some(ScrollbarKind::EditorV(self.group)),
            );
        }
        if (scrollbar_editor.scrollbar_visible(ScrollbarKind::EditorH(self.group))
            || hover == Some(ScrollbarKind::EditorH(self.group)))
            && let Some((offset, len)) = geometry.horizontal
        {
            paint_thumb(
                window,
                Bounds::new(
                    point(
                        bounds.left() + gutter + px(TEXT_PADDING) + px(offset),
                        bounds.bottom() - px(SCROLLBAR_THICKNESS) - px(1.0),
                    ),
                    size(px(len), px(SCROLLBAR_THICKNESS)),
                ),
                hover == Some(ScrollbarKind::EditorH(self.group)),
            );
        }
    }
}

/// Paint one fold chevron (down = expanded, right = folded) in a 10 px box
/// right of the line number, vertically centered in the row.
fn paint_chevron(
    window: &mut Window,
    x: Pixels,
    top: Pixels,
    line_height: f32,
    expanded: bool,
    color: gpui::Rgba,
) {
    let cy = top + px(line_height / 2.0);
    let mut path = PathBuilder::stroke(px(1.5));
    if expanded {
        path.move_to(point(x, cy - px(3.0)));
        path.line_to(point(x + px(5.0), cy + px(3.0)));
        path.line_to(point(x + px(10.0), cy - px(3.0)));
    } else {
        path.move_to(point(x + px(2.0), cy - px(5.0)));
        path.line_to(point(x + px(8.0), cy));
        path.line_to(point(x + px(2.0), cy + px(5.0)));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Shape one visible editor row with its syntax runs. The result is cached
/// per row key by the paint pass; only rows on screen are kept.
fn base_text_run(len: usize, font: &gpui::Font, text_color: gpui::Rgba) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color: text_color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn syntax_text_run(
    len: usize,
    key: Option<fasditor_core::SyntaxKey>,
    theme: &Arc<fasditor_core::Theme>,
    font: &gpui::Font,
    text_color: gpui::Rgba,
) -> TextRun {
    match key {
        Some(key) => {
            // Bold/Italic faces are bundled and share the Regular advance, so
            // theme bold/italic runs stay on the monospace grid. (Requesting
            // them before the faces were bundled made GPUI substitute a wider
            // proportional fallback — DECISIONS 0021, eleventh follow-up.)
            let syntax = theme.syntax_color(key);
            let mut run_font = font.clone();
            if syntax.bold {
                run_font.weight = gpui::FontWeight::BOLD;
            }
            if syntax.italic {
                run_font.style = gpui::FontStyle::Italic;
            }
            TextRun {
                len,
                font: run_font,
                color: crate::theme::to_rgba(syntax.color).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        }
        None => base_text_run(len, font, text_color),
    }
}

/// Shape one visible editor row with its syntax runs. Color literals drop
/// their syntax colour/style and use the muted base text colour so the swatch
/// behind them stays readable. The result is cached per row key by the paint
/// pass; only rows on screen are kept.
fn shape_row(
    row: &Row,
    theme: &Arc<fasditor_core::Theme>,
    font: &gpui::Font,
    font_size: gpui::Pixels,
    text_color: gpui::Rgba,
    window: &mut Window,
) -> gpui::ShapedLine {
    let text_runs: Vec<TextRun> = if row.runs.is_empty() {
        vec![base_text_run(row.text.len(), font, text_color)]
    } else {
        let mut runs = Vec::new();
        let mut cursor = 0usize;
        let mut color_index = 0usize;
        for (len, key) in &row.runs {
            let run_end = cursor + *len;
            let mut pos = cursor;
            while pos < run_end {
                while color_index < row.colors.len() && row.colors[color_index].end <= pos {
                    color_index += 1;
                }
                let Some(color) = row.colors.get(color_index) else {
                    runs.push(syntax_text_run(
                        run_end - pos,
                        *key,
                        theme,
                        font,
                        text_color,
                    ));
                    break;
                };
                if color.start > pos {
                    let end = color.start.min(run_end);
                    runs.push(syntax_text_run(end - pos, *key, theme, font, text_color));
                    pos = end;
                } else {
                    let end = color.end.min(run_end);
                    runs.push(base_text_run(end - pos, font, text_color));
                    pos = end;
                }
            }
            cursor = run_end;
        }
        runs
    };
    window.text_system().shape_line(
        SharedString::from(row.text.clone()),
        font_size,
        &text_runs,
        None,
    )
}

/// Clip a line's highlight runs (byte lengths covering the whole line) to
/// the byte range `[start, end)`, re-based at 0. Empty input stays empty.
fn slice_runs(
    runs: &[(usize, Option<fasditor_core::SyntaxKey>)],
    start: usize,
    end: usize,
) -> Vec<(usize, Option<fasditor_core::SyntaxKey>)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for (len, key) in runs {
        let run_start = cursor;
        let run_end = cursor + len;
        cursor = run_end;
        let clipped_start = run_start.max(start);
        let clipped_end = run_end.min(end);
        if clipped_start < clipped_end {
            out.push((clipped_end - clipped_start, *key));
        }
    }
    out
}

/// Indentation of one rendered row: leading columns, whether the row holds
/// only whitespace, and the char positions where its guide lines sit.
#[derive(Default)]
struct IndentState {
    columns: usize,
    blank: bool,
    guides: Vec<usize>,
}

/// Leading-whitespace indentation guide positions: one at each indent level
/// boundary before the line's content. Tabs advance to the next tab stop;
/// guide values map to the char index used for x lookup.
fn indentation(text: &str, indent: fasditor_core::Indent) -> IndentState {
    let unit = indent.width().max(1);
    let mut columns = 0usize;
    let mut char_index = 0usize;
    let mut blank = true;
    let mut boundaries = vec![(0usize, 0usize)];
    for ch in text.chars() {
        match ch {
            ' ' => columns += 1,
            '\t' => columns = (columns / unit + 1) * unit,
            _ => {
                blank = false;
                break;
            }
        }
        char_index += 1;
        boundaries.push((columns, char_index));
    }
    let mut guides = Vec::new();
    let mut level = 0usize;
    while level < columns {
        if let Some(&(_, index)) = boundaries.iter().find(|(column, _)| *column == level) {
            guides.push(index);
        }
        level += unit;
    }
    IndentState {
        columns,
        blank,
        guides,
    }
}

/// Plain column positions of the guides for `columns` of indentation.
fn guide_columns(columns: usize, indent: fasditor_core::Indent) -> Vec<usize> {
    let unit = indent.width().max(1);
    let mut guides = Vec::new();
    let mut level = 0usize;
    while level < columns {
        guides.push(level);
        level += unit;
    }
    guides
}

/// Continue guides across empty or whitespace-only rows using the deepest of
/// the row's own indentation and the nearest non-blank rows above and below,
/// so vertical lines do not break at blank lines.
fn fill_blank_guides(states: &mut [IndentState], indent: fasditor_core::Indent) {
    let mut next = vec![None; states.len()];
    let mut upcoming = None;
    for index in (0..states.len()).rev() {
        next[index] = upcoming;
        if !states[index].blank {
            upcoming = Some(states[index].columns);
        }
    }
    let mut previous = None;
    for (state, upcoming) in states.iter_mut().zip(next) {
        if state.blank {
            let depth = state
                .columns
                .max(previous.unwrap_or(0))
                .max(upcoming.unwrap_or(0));
            state.guides = guide_columns(depth, indent);
        } else {
            previous = Some(state.columns);
        }
    }
}

/// Byte offset for the `chars`-th char of `text`.
fn byte_index_for_char(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fasditor_core::Indent;

    fn guides(text: &str, indent: Indent) -> Vec<usize> {
        indentation(text, indent).guides
    }

    #[test]
    fn indent_guides_follow_space_width() {
        assert_eq!(guides("x", Indent::Spaces(4)), Vec::<usize>::new());
        assert_eq!(guides("    x", Indent::Spaces(4)), vec![0]);
        assert_eq!(guides("        x", Indent::Spaces(4)), vec![0, 4]);
        assert_eq!(guides("    x", Indent::Spaces(2)), vec![0, 2]);
        assert_eq!(guides("   ", Indent::Spaces(4)), vec![0]);
        assert_eq!(guides("", Indent::Spaces(4)), Vec::<usize>::new());
    }

    #[test]
    fn indent_guides_follow_tabs_and_mixed_whitespace() {
        assert_eq!(guides("\t\tx", Indent::Tabs), vec![0, 1]);
        assert_eq!(guides("\tx", Indent::Tabs), vec![0]);
        assert_eq!(guides("    \t    x", Indent::Spaces(4)), vec![0, 4, 5]);
    }

    #[test]
    fn blank_lines_continue_guides_from_neighbours() {
        let indent = Indent::Spaces(2);
        let mut states = vec![
            indentation("      <button>", indent),
            indentation("", indent),
            indentation("      <span>", indent),
        ];
        fill_blank_guides(&mut states, indent);
        assert_eq!(states[1].guides, vec![0, 2, 4]);

        // A blank line takes the deeper side when neighbours differ, and a
        // whitespace-only line keeps its own extra depth.
        let mut states = vec![
            indentation("  a", indent),
            indentation("", indent),
            indentation("      b", indent),
            indentation("", indent),
            indentation("    c", indent),
        ];
        fill_blank_guides(&mut states, indent);
        assert_eq!(states[1].guides, vec![0, 2, 4]);
        assert_eq!(states[3].guides, vec![0, 2, 4]);
        assert_eq!(states[0].guides, vec![0]);
        assert_eq!(states[2].guides, vec![0, 2, 4]);

        let mut states = vec![indentation("  ", indent), indentation("    x", indent)];
        fill_blank_guides(&mut states, indent);
        assert_eq!(states[0].guides, vec![0, 2]);
    }
}
