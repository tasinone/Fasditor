//! Fasditor entry point. M0 step 2: open a UTF-8 file read-only, with a line-number gutter.

mod theme_tmp;
mod viewer;

use std::path::PathBuf;

// `prelude` brings `AppContext::new` and `TaskExt::detach_and_log_err` into scope.
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
// Selects the native windowing/text backend for the host OS (Win32 + DirectWrite on Windows).
use gpui_platform::application;
use viewer::FileView;

fn main() {
    // The first positional argument is the file to open; anything else is ignored for now.
    let path: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    application().run(|cx: &mut App| {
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
            move |window, cx| cx.new(|cx| FileView::new(path.clone(), window, cx)),
        )
        // Opening is async; log failure instead of panicking so a bad GPU/driver cannot crash.
        .detach_and_log_err(cx);

        // Default `QuitMode` quits when the last window closes on Windows/Linux.
        cx.activate(true);
    });
}
