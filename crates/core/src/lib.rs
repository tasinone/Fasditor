//! Pure-Rust editor logic, free of any GPUI dependency.

pub mod edit;
pub mod history;
pub mod movement;
pub mod selection;
pub mod text;
pub mod text_buffer;

pub use edit::Change;
pub use history::{EditKind, HISTORY_CAP_BYTES, History};
pub use selection::Selection;
pub use text::LineEnding;
pub use text_buffer::TextBuffer;
