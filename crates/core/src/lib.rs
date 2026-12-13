//! Pure-Rust editor logic, free of any GPUI dependency.

pub mod edit;
pub mod file;
pub mod history;
pub mod language;
pub mod movement;
pub mod scroll;
pub mod search;
pub mod selection;
pub mod session;
pub mod settings;
pub mod text;
pub mod text_buffer;
pub mod theme;

pub use edit::Change;
pub use file::{
    DirEntryInfo, FileError, LoadedText, OpenSize, create_folder, create_new_file, list_dir,
    read_text_file, rename_path, save_text_file, sort_dir_entries, validate_name,
};
pub use history::{EditKind, HISTORY_CAP_BYTES, History};
pub use language::Language;
pub use scroll::{clamp_scroll_x, max_scroll_x, scroll_x_for_caret};
pub use search::{SearchError, SearchOptions, apply_replacements, find_matches};
pub use selection::Selection;
pub use session::{Session, SessionGroup, SessionTab, SessionWindow};
pub use settings::Settings;
pub use text::{Indent, LineEnding, detect_indent, normalize_line_endings, wrap_line_ranges};
pub use text_buffer::{FoldRange, TextBuffer, fold_ranges};
pub use theme::{
    Color, SyntaxColor, SyntaxColors, SyntaxKey, Theme, ThemeError, ThemeKind, UiColors,
    parse_theme, parse_user_theme,
};
