//! Fasditor entry point. Open a UTF-8 file, edit it, and save it with Ctrl+S.

mod editor;
mod editor_element;
mod font;
mod highlight;
mod theme;

use std::path::PathBuf;
use std::sync::Arc;

use fasditor_core::Theme;

// `prelude` brings `AppContext::new` and `TaskExt::detach_and_log_err` into scope.
use gpui::{
    App, Bounds, Context, Div, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
// Selects the native windowing/text backend for the host OS (Win32 + DirectWrite on Windows).
use gpui_platform::application;

use editor::{Editor, EditorStateView, LoadError};

/// What the root draws: either the editor itself, or a short message.
enum Body {
    Editor,
    Hint,
    Error(String),
    Loading,
}

/// Root view: owns the editor and shows a message when there is no document.
/// The window title is kept in step by the editor itself, which is the view that
/// actually re-renders on every edit.
struct Root {
    editor: gpui::Entity<Editor>,
    theme: Arc<Theme>,
}

impl Root {
    fn new(editor: gpui::Entity<Editor>, theme: Arc<Theme>) -> Self {
        Self { editor, theme }
    }
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.editor.read_with(cx, |editor, _| match editor.state() {
            EditorStateView::Ready(_, _) => Body::Editor,
            EditorStateView::Hint => Body::Hint,
            EditorStateView::Loading => Body::Loading,
            EditorStateView::Error { path, error } => {
                let message = match error {
                    LoadError::NotUtf8 => format!(
                        "Can't open {}. Only UTF-8 text files are supported.",
                        path.display()
                    ),
                    LoadError::Other(detail) => {
                        format!("Can't open {}. {}", path.display(), detail)
                    }
                };
                Body::Error(message)
            }
        });

        let container = div().size_full().bg(theme::to_rgba(self.theme.ui.editor));
        let muted = theme::to_rgba(self.theme.ui.text_muted);
        match body {
            Body::Editor => container.child(self.editor.clone()),
            Body::Hint | Body::Loading => {
                container.child(message_view("Usage: fasditor <file>", muted))
            }
            Body::Error(message) => container.child(message_view(&message, muted)),
        }
    }
}

/// A centered, muted one-line message.
fn message_view(text: &str, color: gpui::Rgba) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .text_size(px(editor::FONT_SIZE))
        .text_color(color)
        .child(SharedString::from(text.to_string()))
}

fn main() {
    // The first positional argument is the file to open; anything else is ignored for now.
    let path: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    application().run(|cx: &mut App| {
        // Register the embedded editor font before any window exists, so the first
        // frame is already shaped with JetBrains Mono.
        let editor_font = font::load(cx);
        // A built-in theme that fails to load is a build error, not a runtime
        // situation to paper over: report it and stop (AGENTS.md section 12.8).
        let theme = match theme::load_dark() {
            Ok(theme) => theme,
            Err(message) => {
                eprintln!("Fasditor: {message}");
                std::process::exit(1);
            }
        };
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);

        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // GPUI has no top-level `title`; the title lives on the titlebar options.
                titlebar: Some(TitlebarOptions {
                    title: Some("Fasditor".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let editor =
                    cx.new(|cx| Editor::new(path.clone(), editor_font, theme.clone(), window, cx));
                cx.new(|_| Root::new(editor, theme))
            },
        )
        // Opening is async; log failure instead of panicking so a bad GPU/driver cannot crash.
        .detach_and_log_err(cx);

        // Default `QuitMode` quits when the last window closes on Windows/Linux.
        cx.activate(true);
    });
}
