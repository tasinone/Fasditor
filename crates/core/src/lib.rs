//! Pure-Rust editor logic, free of any GPUI dependency.

pub mod color;
pub mod edit;
pub mod file;
pub mod file_icon;
pub mod git_status;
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

pub use color::{ColorLiteral, find_color_literals};
pub use edit::Change;
pub use file::{
    DirEntryInfo, FileError, LoadedText, create_folder, create_new_file, list_dir, read_text_file,
    rename_path, save_text_file, validate_name,
};
pub use file_icon::{FileIcon, file_icon};
pub use git_status::{GitChange, GitEntry, GitStatusIndex, parse_git_status};
pub use history::{EditKind, History};
pub use language::Language;
pub use scroll::{clamp_scroll_x, scroll_x_for_caret};
pub use search::{SearchOptions, apply_replacements, find_matches};
pub use selection::Selection;
pub use session::{Session, SessionGroup, SessionTab, SessionWindow};
pub use settings::Settings;
pub use text::{Indent, LineEnding, detect_indent, normalize_line_endings, wrap_line_ranges};
pub use text_buffer::{FoldRange, TextBuffer, fold_ranges, is_line_break};
pub use theme::{Color, SyntaxKey, Theme, ThemeKind, parse_theme, parse_user_theme};
