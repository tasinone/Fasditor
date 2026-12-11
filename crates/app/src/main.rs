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
    App, Bounds, Context, Render, TitlebarOptions, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, size,
};
// Selects the native windowing/text backend for the host OS (Win32 + DirectWrite on Windows).
use gpui_platform::application;

use editor::Editor;

/// Root view: owns the editor, which renders its own tabs and empty/loading/
/// error states. The window title is also kept in step by the editor itself.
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
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::to_rgba(self.theme.ui.editor))
            .child(self.editor.clone())
    }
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
