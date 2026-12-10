//! Pure-Rust editor logic, free of any GPUI dependency.

pub mod text_buffer;

pub use text_buffer::{LineEnding, TextBuffer};
