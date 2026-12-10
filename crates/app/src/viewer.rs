//! Read-only file viewer: loads a UTF-8 file off the UI thread and renders only the
//! visible lines in a virtualized GPUI list.

use std::ops::Range;
use std::path::{Path, PathBuf};

use fasditor_core::TextBuffer;
use gpui::{
    App, Context, Div, FocusHandle, KeyDownEvent, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use crate::theme_tmp::{EDITOR, LINE_NUMBER, TEXT, TEXT_MUTED};

/// Code font size and line height, per the spec (14 px, whole-pixel 20 px).
const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;

/// Why a file could not be shown.
#[derive(Debug, Clone)]
enum LoadError {
    NotUtf8,
    Other(String),
}

/// A successfully loaded file.
struct Loaded {
    buffer: TextBuffer,
}

/// What the window is currently showing.
enum Document {
    /// No path was given on the command line.
    Hint,
    /// The file failed to load.
    Error { path: PathBuf, error: LoadError },
    /// The file is loaded and ready to render.
    Ready(Loaded),
}

pub struct FileView {
    document: Document,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Resolved once: querying the text system is cheap but not per-frame cheap.
    font_family: SharedString,
}

impl FileView {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let document = match path {
            None => Document::Hint,
            Some(path) => {
                load_in_background(path.clone(), cx);
                // Placeholder until the background read finishes; paints nothing visible.
                Document::Error {
                    path,
                    error: LoadError::Other(String::new()),
                }
            }
        };

        Self {
            document,
            focus_handle,
            scroll: UniformListScrollHandle::new(),
            font_family: monospace_family(window),
        }
    }

    /// Called from the background read with the file's text or a load error.
    fn apply_read(
        &mut self,
        path: PathBuf,
        result: Result<String, LoadError>,
        cx: &mut Context<Self>,
    ) {
        self.document = match result {
            Ok(text) => Document::Ready(Loaded {
                buffer: TextBuffer::from_string(text),
            }),
            Err(error) => Document::Error { path, error },
        };
        // A newer document starts at the top, never at the old scroll position.
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    /// One visible line: fixed-width right-aligned number, then the line text.
    ///
    /// Returns a concrete `Div` (not `impl IntoElement`) so the returned element owns
    /// every string it shows and does not borrow `self`; the list closure re-enters the
    /// view many times per frame and cannot hold a borrow.
    fn render_line(index: usize, buffer: &TextBuffer, gutter_width: f32) -> Div {
        let number = SharedString::from((index + 1).to_string());
        let text = SharedString::from(buffer.line(index));
        div()
            .flex()
            .flex_row()
            .h(px(LINE_HEIGHT))
            .child(
                div()
                    .flex_none()
                    .w(px(gutter_width))
                    .h(px(LINE_HEIGHT))
                    // Right-align so numbers hug the code edge and one digit lines up.
                    .flex()
                    .justify_end()
                    .items_center()
                    .pr_2()
                    .text_size(px(FONT_SIZE))
                    .line_height(px(LINE_HEIGHT))
                    .text_color(LINE_NUMBER)
                    .child(number),
            )
            .child(
                div()
                    .h(px(LINE_HEIGHT))
                    .flex_1()
                    .text_size(px(FONT_SIZE))
                    .line_height(px(LINE_HEIGHT))
                    .text_color(TEXT)
                    .whitespace_nowrap()
                    .child(text),
            )
    }

    fn scroll_to_line(&self, line: usize) {
        self.scroll.scroll_to_item_strict(line, ScrollStrategy::Top);
    }

    fn page_rows(window: &Window) -> usize {
        let rows = (window.viewport_size().height / px(LINE_HEIGHT)) as usize;
        rows.max(1)
    }
}

/// Chooses a monospace family that exists on this machine.
///
/// JetBrains Mono is the spec font but is not bundled yet (assets/fonts is absent), so
/// the first installed fallback wins. `.SystemUIFont` is always available.
fn monospace_family(window: &Window) -> SharedString {
    let available = window.text_system().all_font_names();
    for candidate in [
        "JetBrains Mono",
        "Consolas",
        "Cascadia Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Courier New",
    ] {
        if available.iter().any(|name| name == candidate) {
            return SharedString::from(candidate);
        }
    }
    SharedString::from(".SystemUIFont")
}

/// Reads the file off the UI thread, then hands the result back to the view.
fn load_in_background(path: PathBuf, cx: &mut Context<FileView>) {
    cx.spawn(async move |this, cx| {
        let read_path = path.clone();
        let result = cx
            .background_spawn(async move { read_text(&read_path) })
            .await;
        this.update(cx, |view, cx| view.apply_read(path, result, cx))
            .ok();
    })
    .detach();
}

/// Reads a file as UTF-8 text, refusing anything above 100 MB.
fn read_text(path: &Path) -> Result<String, LoadError> {
    const LIMIT: u64 = 100 * 1024 * 1024;
    if let Ok(meta) = std::fs::metadata(path)
        && meta.len() > LIMIT
    {
        return Err(LoadError::Other("file is larger than 100 MB".to_string()));
    }
    let bytes = std::fs::read(path).map_err(|error| LoadError::Other(error.to_string()))?;
    String::from_utf8(bytes).map_err(|_| LoadError::NotUtf8)
}

impl Render for FileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let family = self.font_family.clone();

        let body = match &self.document {
            Document::Hint => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(FONT_SIZE))
                .text_color(TEXT_MUTED)
                .child("Usage: fasditor <file>"),
            Document::Error { path, error } => {
                let message = match error {
                    LoadError::NotUtf8 => format!(
                        "Can't open {}. Only UTF-8 text files are supported.",
                        path.display()
                    ),
                    LoadError::Other(detail) => format!(
                        "Can't open {}. {}",
                        path.display(),
                        if detail.is_empty() {
                            ""
                        } else {
                            detail.as_str()
                        }
                    ),
                };
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_size(px(FONT_SIZE))
                    .text_color(TEXT_MUTED)
                    .child(SharedString::from(message))
            }
            Document::Ready(loaded) => {
                let line_count = loaded.buffer.line_count();
                // Gutter width follows the digit count, so it stays put from line 1 to 99.
                let digits = line_count.to_string().len().max(2);
                let gutter_width = digits as f32 * 8.5 + 16.0;

                let scroll = self.scroll.clone();
                let buffer = loaded.buffer.clone();
                div()
                    .flex_1()
                    .overflow_hidden()
                    .font_family(family.clone())
                    .child(
                        uniform_list(
                            "lines",
                            line_count,
                            move |range: Range<usize>, _window: &mut Window, _cx: &mut App| {
                                let _ = &scroll;
                                range
                                    .map(|index| Self::render_line(index, &buffer, gutter_width))
                                    .collect::<Vec<_>>()
                            },
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
            }
        };

        let last_line = match &self.document {
            Document::Ready(loaded) => loaded.buffer.line_count().saturating_sub(1),
            _ => 0,
        };
        let page = Self::page_rows(window);

        div()
            .id("root")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(EDITOR)
            .text_color(TEXT)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let top = this.scroll.0.borrow().base_handle.top_item();
                let target = match event.keystroke.key.as_str() {
                    "pageup" => top.saturating_sub(page),
                    "pagedown" => (top + page).min(last_line),
                    "home" => 0,
                    "end" => last_line,
                    _ => return,
                };
                this.scroll_to_line(target);
                // Scrolling changes visible content, so ask for one frame.
                cx.notify();
                let _ = window;
            }))
            .child(body)
    }
}
