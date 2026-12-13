//! Fasditor entry point. Open a UTF-8 file, edit it, and save it with Ctrl+S.

mod commands;
mod editor;
mod editor_element;
mod font;
mod highlight;
mod theme;

use std::borrow::Cow;
use std::path::PathBuf;

use fasditor_core::ThemeKind;

// `prelude` brings `AppContext::new` and `TaskExt::detach_and_log_err` into scope.
use gpui::{
    App, Bounds, Context, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
// Selects the native windowing/text backend for the host OS (Win32 + DirectWrite on Windows).
use gpui_platform::application;

use editor::Editor;

/// Root view: just the editor, which renders its own chrome, tabs and
/// empty/loading/error states (and paints its own background so theme
/// switching needs no cooperation from here).
struct Root {
    editor: gpui::Entity<Editor>,
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.editor.clone())
    }
}

/// Embedded assets served to GPUI's image loader (currently just the
/// title-bar logo). Icons use `svg().data()` and need no entry here.
struct EmbeddedAssets;

impl gpui::AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            "logo.png" => Some(Cow::Borrowed(include_bytes!("../../../app-logo.png"))),
            _ => None,
        })
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(vec!["logo.png".into()])
    }
}

fn main() {
    // The first positional argument is the file to open; anything else is ignored for now.
    let path: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    application()
        .with_assets(EmbeddedAssets)
        .run(|cx: &mut App| {
            // Register the embedded editor font before any window exists, so the first
            // frame is already shaped with JetBrains Mono.
            let editor_font = font::load(cx);
            // A built-in theme that fails to load is a build error, not a runtime
            // situation to paper over: report it and stop (AGENTS.md section 12.8).
            let dark = match theme::load_dark() {
                Ok(theme) => theme,
                Err(message) => {
                    eprintln!("Fasditor: {message}");
                    std::process::exit(1);
                }
            };
            let light = match theme::load_light() {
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
                    // Menus, tab arrows and window buttons must never overlap.
                    window_min_size: Some(size(px(760.0), px(420.0))),
                    // GPUI has no top-level `title`; the title lives on the titlebar
                    // options. Transparent = hide the OS titlebar; we draw our own.
                    titlebar: Some(TitlebarOptions {
                        title: Some("Fasditor".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    // First launch follows the OS appearance (persisting the choice
                    // comes with the settings step).
                    let initial = if window.appearance() == gpui::WindowAppearance::Light {
                        ThemeKind::Light
                    } else {
                        ThemeKind::Dark
                    };
                    let editor = cx.new(|cx| {
                        Editor::new(
                            path.clone(),
                            editor_font,
                            dark.clone(),
                            light.clone(),
                            initial,
                            window,
                            cx,
                        )
                    });
                    // Unsaved-changes guard for every platform close path
                    // (Alt+F4, taskbar close, our own close button).
                    let editor_handle = editor.clone();
                    window.on_window_should_close(cx, move |window, cx| {
                        editor_handle.update(cx, |view, cx| view.begin_window_close(window, cx))
                    });
                    cx.new(|_| Root { editor })
                },
            )
            // Opening is async; log failure instead of panicking so a bad GPU/driver cannot crash.
            .detach_and_log_err(cx);

            // Default `QuitMode` quits when the last window closes on Windows/Linux.
            cx.activate(true);
        });
}
