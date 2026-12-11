//! Pure-Rust editor logic, free of any GPUI dependency.

pub mod edit;
pub mod file;
pub mod history;
pub mod language;
pub mod movement;
pub mod scroll;
pub mod selection;
pub mod text;
pub mod text_buffer;
pub mod theme;

pub use edit::Change;
pub use file::{
    DirEntryInfo, FileError, LoadedText, OpenSize, list_dir, read_text_file, save_text_file,
    sort_dir_entries,
};
pub use history::{EditKind, HISTORY_CAP_BYTES, History};
pub use language::Language;
pub use scroll::{clamp_scroll_x, max_scroll_x, scroll_x_for_caret};
pub use selection::Selection;
pub use text::{Indent, LineEnding, detect_indent, normalize_line_endings};
pub use text_buffer::TextBuffer;
pub use theme::{
    Color, SyntaxColor, SyntaxColors, SyntaxKey, Theme, ThemeError, ThemeKind, UiColors,
    parse_theme,
};
