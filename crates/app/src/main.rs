//! Fasditor entry point. Open a UTF-8 file, edit it, and save it with Ctrl+S.

// Release builds are GUI-subsystem apps; otherwise Windows opens a console window
// when the exe is launched from Explorer or a shortcut. Debug builds keep the
// console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod editor;
mod editor_element;
mod font;
mod highlight;
mod live_server;
mod settings;
mod theme;

use std::borrow::Cow;
use std::path::PathBuf;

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

/// Window bounds for the first window: the last session's rectangle when
/// it still lands on a connected display (a monitor unplugged since then
/// must not strand the window off-screen), else a centered default.
fn restored_bounds(cx: &App, saved: Option<&fasditor_core::SessionWindow>) -> WindowBounds {
    let Some(saved) = saved else {
        return WindowBounds::Windowed(Bounds::centered(None, size(px(1250.0), px(780.0)), cx));
    };
    let size = size(px(saved.width.max(760.0)), px(saved.height.max(420.0)));
    let centre = (saved.x + saved.width / 2.0, saved.y + saved.height / 2.0);
    let on_screen = cx.displays().iter().any(|display| {
        let visible = display.visible_bounds();
        let left = f32::from(visible.origin.x);
        let top = f32::from(visible.origin.y);
        centre.0 >= left
            && centre.0 < left + f32::from(visible.size.width)
            && centre.1 >= top
            && centre.1 < top + f32::from(visible.size.height)
    });
    let bounds = if on_screen {
        Bounds {
            origin: gpui::point(px(saved.x), px(saved.y)),
            size,
        }
    } else {
        Bounds::centered(None, size, cx)
    };
    if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

fn main() {
    // The first positional argument is the file to open; anything else is
    // ignored except --new-window (File > New Window: blank start with
    // no session restore, see StartupData::fresh_window).
    let mut path: Option<PathBuf> = None;
    let mut fresh_window = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--new-window" {
            fresh_window = true;
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        }
    }

    application()
        .with_assets(EmbeddedAssets)
        .run(move |cx: &mut App| {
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
            // Loaded once; the editor owns them and writes them back on change.
            let settings = settings::load_settings();
            let session = if fresh_window {
                fasditor_core::Session::default()
            } else {
                settings::load_session()
            };
            let session_window = session.window.clone();
            let window_bounds = restored_bounds(cx, session_window.as_ref());

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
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
                    let editor = cx.new(|cx| {
                        Editor::new(
                            path.clone(),
                            editor_font,
                            dark.clone(),
                            light.clone(),
                            editor::StartupData {
                                settings: settings.clone(),
                                session: session.clone(),
                                fresh_window,
                            },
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
