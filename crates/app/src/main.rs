//! Fasditor entry point. M0 step 1: one window, a solid background, clean close.

use gpui::{
    App, Bounds, Context, IntoElement, Render, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
// Selects the native windowing/text backend for the host OS (Win32 + DirectWrite on Windows).
use gpui_platform::application;

/// The root view. It holds no state yet, so it simply paints the window background.
struct RootView;

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // `size_full` fills the window; `bg` is the solid paint layer behind all future UI.
        div().size_full().bg(rgb(0x1e1e2e))
    }
}

fn main() {
    // `application()` builds the platform app and `run` owns the event loop until quit.
    application().run(|cx: &mut App| {
        // Center a fixed-size window on the primary display.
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
            // The closure creates the root view; GPUI keeps it alive for the window.
            |_window, cx| cx.new(|_| RootView),
        )
        // Opening is async; log failure instead of panicking so a bad GPU/driver cannot crash.
        .detach_and_log_err(cx);

        // Default `QuitMode` quits when the last window closes on Windows/Linux.
        cx.activate(true);
    });
}
