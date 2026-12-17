//! Editable editor state: selection, undo history, keyboard commands and the
//! `EntityInputHandler` that receives typed text (including IME commits).
//!
//! The view is just a `div` wrapping [`crate::editor_element::EditorElement`], which
//! does the painting. This keeps all editing logic independent of drawing.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fasditor_core::{
    Change, DirEntryInfo, EditKind, FileError, FileIcon, FoldRange, GitChange, GitEntry,
    GitStatusIndex, History, Indent, Language, LoadedText, SearchOptions, Selection, Settings,
    TextBuffer, Theme, ThemeKind, create_folder, create_new_file, detect_indent, edit, file_icon,
    fold_ranges, is_line_break, list_dir, movement, normalize_line_endings, parse_git_status,
    read_text_file, rename_path, save_text_file, validate_name,
};
use gpui::{
    ClipboardItem, Context, EntityInputHandler, FocusHandle, KeyDownEvent, PathPromptOptions,
    ScrollDelta, ScrollEvent, UTF16Selection, Window, prelude::*,
};

use fasditor_core::settings::{FONT_MAX_SIZE, FONT_MIN_SIZE};

use crate::commands::{CommandId, MenuKind};
use crate::editor_element::EditorElement;
use crate::font::EditorFont;

/// Default code font size, per the spec (14 px). Zoom adjusts the live
/// per-editor size between the settings limits (8–40 px).
pub const FONT_SIZE: f32 = 14.0;

/// Whole-pixel line height for a code font size: 1.4× the size (spec).
pub fn line_height_for(font_size: f32) -> f32 {
    (font_size * 1.4).round()
}

/// Byte ranges of one logical line's visual segments (one whole-line range
/// when wrap is off). Free function so callers holding `&mut Document` can
/// scroll by visual rows without borrowing the editor too.
fn segments_of(
    document: &Document,
    line: usize,
    wrap: bool,
    max_chars: usize,
) -> Vec<Range<usize>> {
    let buffer = document.buffer();
    let content = buffer.line_content_bounds(line);
    let text = buffer.slice(content);
    if wrap {
        fasditor_core::wrap_line_ranges(&text, max_chars)
    } else {
        std::iter::once(0..text.len()).collect()
    }
}
/// Caret bar width.
pub const CARET_WIDTH: f32 = 2.0;
/// Lines kept visible above and below the caret when scrolling it into view.
const SCROLL_MARGIN_LINES: usize = 3;

/// Small buffers reparse synchronously on the UI thread so typed characters
/// get their colours before the next frame; larger buffers stay on a
/// background thread. An incremental tree-only parse of a file this size is
/// cheap; measured cost is recorded in docs/PERF.md.
const SYNC_PARSE_LIMIT: usize = 64 * 1024;
/// Horizontal padding inside the gutter and between gutter and code.
pub const TEXT_PADDING: f32 = 8.0;
/// Title bar height (custom-drawn row at the top of the window).
pub const TITLE_BAR_HEIGHT: f32 = 32.0;
/// Tab strip height.
pub const TAB_STRIP_HEIGHT: f32 = 30.0;
/// Width of the fixed tab-bar icon holder at the workspace's right edge.
pub const TAB_HOLDER_WIDTH: f32 = 88.0;

/// Hash of a line's text, font size and highlight runs, used as the cache key.
/// Runs are `(byte length, syntax kind)` segments covering the line; `None`
/// means unhighlighted base text.
pub fn line_key(
    text: &str,
    font_size: f32,
    runs: &[(usize, Option<fasditor_core::SyntaxKey>)],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    font_size.to_bits().hash(&mut hasher);
    for (len, key) in runs {
        len.hash(&mut hasher);
        key.map(|key| key as u8).hash(&mut hasher);
    }
    hasher.finish()
}

/// One applied buffer change, captured for syntax-tree and span upkeep.
/// The start position is valid for both the old and the new text: an edit
/// never alters the prefix before its start.
struct EditInfo {
    start_byte: usize,
    removed: String,
    inserted: String,
    start_point: tree_sitter::Point,
}

/// Blankness and indentation width of one line, as the fold scanner sees it
/// (spaces 1, tabs 4). `None` for a whitespace-only line.
fn fold_line_indent(line: &str) -> Option<usize> {
    if line.trim().is_empty() {
        return None;
    }
    let mut width = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => width += 1,
            '\t' => width += 4,
            _ => break,
        }
    }
    Some(width)
}

/// Capture `change` against the already-mutated `buffer` (the prefix before
/// the edit is unchanged, so positions computed now describe the old text too).
fn edit_info(buffer: &TextBuffer, change: &Change) -> EditInfo {
    let start_byte = buffer.byte_of_char(change.range.start);
    let line = buffer.line_of(change.range.start);
    let line_start_byte = buffer.byte_of_char(buffer.line_content_bounds(line).start);
    EditInfo {
        start_byte,
        removed: change.removed.clone(),
        inserted: change.inserted.clone(),
        start_point: tree_sitter::Point {
            row: line,
            column: start_byte - line_start_byte,
        },
    }
}

/// Why a file could not be shown.
#[derive(Debug, Clone)]
pub enum LoadError {
    NotUtf8,
    Other(String),
}

/// The loaded, editable document.
struct VisibleHighlights {
    revision: u64,
    generation: u64,
    range: Range<usize>,
    spans: Arc<Vec<crate::highlight::Span>>,
}

/// State shared by every view (split tab) of the same file: text, undo
/// history, identity and syntax state. Held behind an `Rc<RefCell<..>>` so
/// splits see edits and saves live instead of keeping diverging copies.
struct SharedFile {
    buffer: TextBuffer,
    history: History,
    /// File this document saves to, or `None` for an untitled tab.
    path: Option<PathBuf>,
    /// Tab label: the file name, or "Untitled-1", "Untitled-2", ...
    title: String,
    /// Whether the file started with a UTF-8 BOM, so saving restores it exactly.
    has_bom: bool,
    /// Indentation style detected when the file opened; Tab uses it.
    indent: Indent,
    /// Language detected from the file extension; drives syntax highlighting.
    language: Language,
    /// True while a background save of this file is running.
    save_in_flight: bool,
    /// Previous syntax tree, handed to the next background parse so it only
    /// re-analyzes what changed. `None` while a parse is running.
    syntax_tree: Option<tree_sitter::Tree>,
    /// Buffer revision the current tree was parsed from.
    parsed_revision: Option<u64>,
    /// Bumped whenever the syntax tree or text changes, for the visible-range
    /// highlight cache.
    syntax_generation: u64,
    /// True while a background parse is running.
    parse_in_flight: bool,
    /// Set when syntax state was dropped after the file had been parsed
    /// (reload, undo/redo, language change). A small buffer then parses
    /// synchronously before paint instead of flashing plain text.
    sync_parse_needed: bool,
    /// Bumped whenever syntax state is dropped while a parse may be running
    /// (undo/redo, reload, language change); a parse started under an older
    /// epoch is discarded instead of being stored as the incremental base.
    parse_epoch: u64,
    /// Tree edits made while a parse is running (the tree is checked out
    /// then); applied to the returned tree before the next parse.
    pending_tree_edits: Vec<tree_sitter::InputEdit>,
    /// `(history revision, longest line chars)` for the horizontal
    /// scrollbar, refreshed lazily in prepaint when the revision moved.
    longest_cache: Option<(u64, usize)>,
}

/// One tab's view of a [`SharedFile`]: caret, scroll, folds and highlight
/// cache are independent per split, while the buffer/history are shared.
pub struct Document {
    shared: std::rc::Rc<std::cell::RefCell<SharedFile>>,
    pub selection: Selection,
    /// UTF-16 range of an in-progress IME composition, when the platform marks one.
    pub marked_utf16: Option<Range<usize>>,
    /// First visible line, kept per tab so switching tabs restores the view.
    pub scroll_line: usize,
    /// First visible wrapped segment within `scroll_line` (word wrap only;
    /// ignored when wrap is off).
    pub scroll_seg: usize,
    /// Horizontal scroll offset in pixels, kept per tab like `scroll_line`.
    pub scroll_x: f32,
    /// Fold ranges for `folds_revision`, recomputed lazily in render.
    pub folds: Vec<FoldRange>,
    /// Start lines currently folded (their bodies are hidden).
    pub folded: std::collections::HashSet<usize>,
    folds_revision: Option<u64>,
    /// Cached visible-range highlight spans, read by the paint pass.
    visible_highlights: Option<VisibleHighlights>,
}

impl SharedFile {
    fn new(title: String) -> SharedFile {
        SharedFile {
            buffer: TextBuffer::from_string(String::new()),
            history: History::new(),
            path: None,
            title,
            has_bom: false,
            indent: Indent::Spaces(4),
            language: Language::PlainText,
            save_in_flight: false,
            syntax_tree: None,
            parsed_revision: None,
            syntax_generation: 0,
            parse_in_flight: false,
            sync_parse_needed: false,
            parse_epoch: 0,
            pending_tree_edits: Vec::new(),
            longest_cache: None,
        }
    }

    /// Replace the shared text from disk (revert): undo history resets to
    /// clean, indentation is re-detected and syntax state is dropped so the
    /// new text reparses. Views clamp their own caret/scroll afterwards.
    fn reload_from_text(&mut self, text: String, has_bom: bool) {
        self.indent = detect_indent(&text);
        self.buffer = TextBuffer::from_string(text);
        self.has_bom = has_bom;
        self.history.reset_clean();
        self.invalidate_syntax();
        self.longest_cache = None;
    }

    /// Drop syntax and highlight state and make any in-flight parse result
    /// stale, so it cannot seed the next incremental parse with a tree from
    /// text that no longer exists.
    fn invalidate_syntax(&mut self) {
        self.syntax_tree = None;
        self.pending_tree_edits.clear();
        self.parsed_revision = None;
        self.syntax_generation = self.syntax_generation.wrapping_add(1);
        self.parse_epoch = self.parse_epoch.wrapping_add(1);
        self.sync_parse_needed = true;
    }

    /// Fold a finished background parse back into the shared file. Returns
    /// false when the result was discarded because the syntax state was
    /// invalidated while the parse ran.
    fn apply_parse_result(
        &mut self,
        revision: u64,
        epoch: u64,
        tree: Option<tree_sitter::Tree>,
    ) -> bool {
        self.parse_in_flight = false;
        if self.parse_epoch != epoch {
            self.pending_tree_edits.clear();
            return false;
        }
        self.syntax_tree = tree;
        // Edits made while the parse ran could not be applied to the checked-out
        // tree; apply them now so the stored tree matches the current text before
        // it is reused. The parser has already included every earlier edit.
        let queued = std::mem::take(&mut self.pending_tree_edits);
        if let Some(stored) = &mut self.syntax_tree {
            for edit in &queued {
                stored.edit(edit);
            }
        }
        self.syntax_generation = self.syntax_generation.wrapping_add(1);
        self.sync_parse_needed = false;
        let current = self.history.revision();
        if current == revision {
            self.parsed_revision = Some(revision);
        }
        true
    }
}

impl Document {
    fn blank(title: String) -> Document {
        Document::from_shared(std::rc::Rc::new(std::cell::RefCell::new(SharedFile::new(
            title,
        ))))
    }

    fn from_shared(shared: std::rc::Rc<std::cell::RefCell<SharedFile>>) -> Document {
        Document {
            shared,
            selection: Selection::caret(0),
            marked_utf16: None,
            scroll_line: 0,
            scroll_seg: 0,
            scroll_x: 0.0,
            folds: Vec::new(),
            folded: std::collections::HashSet::new(),
            folds_revision: None,
            visible_highlights: None,
        }
    }

    /// A new split view of the same shared file, starting from this view's
    /// caret/scroll/folds but with independent view state.
    fn duplicate_view(&self) -> Document {
        Document {
            shared: std::rc::Rc::clone(&self.shared),
            selection: self.selection,
            marked_utf16: None,
            scroll_line: self.scroll_line,
            scroll_seg: self.scroll_seg,
            scroll_x: self.scroll_x,
            folds: self.folds.clone(),
            folded: self.folded.clone(),
            folds_revision: self.folds_revision,
            visible_highlights: None,
        }
    }

    fn shared(&self) -> std::cell::Ref<'_, SharedFile> {
        self.shared.borrow()
    }

    fn shared_mut(&self) -> std::cell::RefMut<'_, SharedFile> {
        self.shared.borrow_mut()
    }

    pub fn buffer(&self) -> std::cell::Ref<'_, TextBuffer> {
        std::cell::Ref::map(self.shared.borrow(), |shared| &shared.buffer)
    }

    fn buffer_mut(&self) -> std::cell::RefMut<'_, TextBuffer> {
        std::cell::RefMut::map(self.shared.borrow_mut(), |shared| &mut shared.buffer)
    }

    fn history(&self) -> std::cell::Ref<'_, History> {
        std::cell::Ref::map(self.shared.borrow(), |shared| &shared.history)
    }

    fn history_mut(&self) -> std::cell::RefMut<'_, History> {
        std::cell::RefMut::map(self.shared.borrow_mut(), |shared| &mut shared.history)
    }

    fn path_clone(&self) -> Option<PathBuf> {
        self.shared().path.clone()
    }

    fn title_string(&self) -> String {
        self.shared().title.clone()
    }

    fn language(&self) -> Language {
        self.shared().language
    }

    pub fn indent(&self) -> Indent {
        self.shared().indent
    }

    fn is_modified(&self) -> bool {
        self.history().is_modified()
    }

    /// Clamp this view's caret/scroll into the shared buffer and drop view
    /// caches after external text replacement.
    fn clamp_view(&mut self) {
        let (len, last_line) = {
            let shared = self.shared();
            (
                shared.buffer.len_chars(),
                shared.buffer.line_count().saturating_sub(1),
            )
        };
        self.selection = Selection::new(
            self.selection.anchor().min(len),
            self.selection.head().min(len),
        );
        if self.scroll_line > last_line {
            self.scroll_line = last_line;
            self.scroll_seg = 0;
        }
        self.folds.clear();
        self.folded.clear();
        self.folds_revision = None;
        self.visible_highlights = None;
        self.marked_utf16 = None;
    }

    /// Replace the shared text for every view and clamp this one; callers
    /// that share the model clamp the sister views separately.
    #[cfg(test)]
    fn reload_from_text(&mut self, text: String, has_bom: bool) {
        self.shared.borrow_mut().reload_from_text(text, has_bom);
        self.clamp_view();
    }

    /// Drop syntax/highlight state in the shared model and this view's cache.
    fn invalidate_syntax(&mut self) {
        self.shared.borrow_mut().invalidate_syntax();
        self.visible_highlights = None;
    }

    /// Highlight spans for `range`, cached until the text, tree or range
    /// changes. Only the requested range is queried, so the paint pass never
    /// walks the whole file.
    fn highlight_spans_for_range(
        &mut self,
        range: Range<usize>,
    ) -> Arc<Vec<crate::highlight::Span>> {
        if range.is_empty() {
            return Arc::new(Vec::new());
        }
        let (revision, generation, spans) = {
            let shared = self.shared();
            if !crate::highlight::is_enabled(shared.language) {
                return Arc::new(Vec::new());
            }
            let revision = shared.history.revision();
            let generation = shared.syntax_generation;
            if let Some(cache) = &self.visible_highlights
                && cache.revision == revision
                && cache.generation == generation
                && cache.range == range
            {
                return cache.spans.clone();
            }
            let Some(tree) = shared.syntax_tree.as_ref() else {
                return Arc::new(Vec::new());
            };
            let spans = Arc::new(crate::highlight::highlight(
                shared.language,
                &shared.buffer,
                tree,
                range.clone(),
            ));
            (revision, generation, spans)
        };
        self.visible_highlights = Some(VisibleHighlights {
            revision,
            generation,
            range,
            spans: spans.clone(),
        });
        spans
    }

    #[cfg(test)]
    fn apply_parse_result(
        &mut self,
        revision: u64,
        epoch: u64,
        tree: Option<tree_sitter::Tree>,
    ) -> bool {
        let applied = self
            .shared
            .borrow_mut()
            .apply_parse_result(revision, epoch, tree);
        if applied {
            self.visible_highlights = None;
        }
        applied
    }

    /// The largest first-visible (line, segment): the last visible
    /// visual row, so scrolling can bring the final line to the top
    /// of the viewport with empty space below (standard editor
    /// scroll-beyond-last-line behaviour). Every scroll writer clamps
    /// to this.
    fn max_scroll_start(&self, wrap: bool, max_chars: usize) -> (usize, usize) {
        let last_line = self.buffer().line_count().saturating_sub(1);
        let line = self.visible_line_backward(last_line);
        let seg = segments_of(self, line, wrap, max_chars)
            .len()
            .saturating_sub(1);
        (line, seg)
    }

    /// Whether `line` is currently hidden inside a folded block.
    pub fn is_hidden_line(&self, line: usize) -> bool {
        self.folded.iter().any(|&start| {
            start < line
                && self
                    .folds
                    .iter()
                    .any(|fold| fold.start_line == start && line <= fold.end_line)
        })
    }

    /// The end line of the fold starting at `start_line`, if that line can fold.
    pub fn fold_end_at(&self, start_line: usize) -> Option<usize> {
        self.folds
            .iter()
            .find(|fold| fold.start_line == start_line)
            .map(|fold| fold.end_line)
    }

    /// First visible line at or after `line` (falling back to the last
    /// visible line when everything below is folded).
    pub fn visible_line_forward(&self, line: usize) -> usize {
        let last = self.buffer().line_count().saturating_sub(1);
        let mut probe = line.min(last);
        while probe <= last && self.is_hidden_line(probe) {
            probe += 1;
        }
        if probe <= last {
            return probe;
        }
        let mut probe = last;
        while probe > 0 && self.is_hidden_line(probe) {
            probe -= 1;
        }
        probe
    }

    /// Last visible line at or before `line` (line 0 is never hidden, so
    /// the walk always ends on a visible line).
    pub fn visible_line_backward(&self, line: usize) -> usize {
        let mut probe = line.min(self.buffer().line_count().saturating_sub(1));
        while probe > 0 && self.is_hidden_line(probe) {
            probe -= 1;
        }
        probe
    }

    /// Keep the horizontal-scroll longest-line cache exact through one edit
    /// instead of rescanning every line on each keystroke. A single-line edit
    /// only changes one line's length; when that line may have shrunk from
    /// the cached maximum, the cache is dropped so the next scan re-derives it.
    fn note_edit_longest(&mut self, info: &EditInfo) {
        let mut shared = self.shared_mut();
        let new_revision = shared.history.revision();
        let Some((cached_revision, longest)) = shared.longest_cache else {
            return;
        };
        if cached_revision.wrapping_add(1) != new_revision
            || info.removed.chars().any(is_line_break)
            || info.inserted.chars().any(is_line_break)
        {
            shared.longest_cache = None;
            return;
        }
        let bounds = shared.buffer.line_content_bounds(info.start_point.row);
        let new_len = bounds.end - bounds.start;
        let old_len = new_len
            .saturating_sub(info.inserted.chars().count())
            .saturating_add(info.removed.chars().count());
        if new_len >= longest {
            shared.longest_cache = Some((new_revision, new_len));
        } else if old_len >= longest {
            shared.longest_cache = None;
        } else {
            shared.longest_cache = Some((new_revision, longest));
        }
    }

    /// Keep the fold ranges valid through edits that cannot change any line's
    /// blankness or indentation: typing inside a line leaves the fold
    /// structure identical, so the next render skips the full fold scan.
    fn note_edit_folds(&mut self, info: &EditInfo) {
        let valid_revision = {
            let shared = self.shared();
            let new_revision = shared.history.revision();
            if self.folds_revision.map(|rev| rev.wrapping_add(1)) != Some(new_revision)
                || info.removed.chars().any(is_line_break)
                || info.inserted.chars().any(is_line_break)
            {
                return;
            }
            let line = info.start_point.row;
            let new_line = shared.buffer.slice(shared.buffer.line_content_bounds(line));
            let col = info.start_point.column;
            let after = col + info.inserted.len();
            let (Some(prefix), Some(tail)) = (new_line.get(..col), new_line.get(after..)) else {
                return;
            };
            let mut old_line =
                String::with_capacity(prefix.len() + info.removed.len() + tail.len());
            old_line.push_str(prefix);
            old_line.push_str(&info.removed);
            old_line.push_str(tail);
            if fold_line_indent(&old_line) == fold_line_indent(&new_line) {
                Some(new_revision)
            } else {
                None
            }
        };
        if let Some(revision) = valid_revision {
            self.folds_revision = Some(revision);
        }
    }
}

/// One tab's loading state. `path` on `Tab` covers the pre-load identity.
enum TabState {
    Loading,
    Ready(Box<Document>),
    Error { path: PathBuf, error: LoadError },
}

/// A tab: a stable id (background completions address tabs by it, since
/// indices shift when tabs close), the path being loaded, and the state.
struct Tab {
    id: u64,
    path: Option<PathBuf>,
    state: TabState,
}

/// One row of the sidebar file tree. Children load lazily on first expand
/// and stay cached while collapsed.
fn file_icon_asset(kind: FileIcon) -> &'static [u8] {
    match kind {
        FileIcon::Html => include_bytes!("../../../assets/icons/html.svg"),
        FileIcon::Css => include_bytes!("../../../assets/icons/css.svg"),
        FileIcon::JavaScript => include_bytes!("../../../assets/icons/javascript.svg"),
        FileIcon::TypeScript => include_bytes!("../../../assets/icons/typescript.svg"),
        FileIcon::Python => include_bytes!("../../../assets/icons/python.svg"),
        FileIcon::Xml => include_bytes!("../../../assets/icons/xml.svg"),
        FileIcon::Php => include_bytes!("../../../assets/icons/php.svg"),
        FileIcon::Json => include_bytes!("../../../assets/icons/json.svg"),
        FileIcon::Markdown => include_bytes!("../../../assets/icons/markdown.svg"),
        FileIcon::Image => include_bytes!("../../../assets/icons/image.svg"),
        FileIcon::Video => include_bytes!("../../../assets/icons/video.svg"),
        FileIcon::Audio => include_bytes!("../../../assets/icons/audio.svg"),
        FileIcon::Font => include_bytes!("../../../assets/icons/font.svg"),
        FileIcon::Config => include_bytes!("../../../assets/icons/config.svg"),
        FileIcon::Git => include_bytes!("../../../assets/icons/git.svg"),
        FileIcon::Readme => include_bytes!("../../../assets/icons/readme.svg"),
        FileIcon::License => include_bytes!("../../../assets/icons/key.svg"),
        FileIcon::Text => include_bytes!("../../../assets/icons/file-text.svg"),
        FileIcon::Unsupported => include_bytes!("../../../assets/icons/file-exclamation.svg"),
    }
}

/// Icon colour from the active theme: syntax colours for language/file kinds,
/// muted for plain text and the error colour for unsupported binaries.
fn file_icon_color(kind: FileIcon, theme: &Theme) -> gpui::Rgba {
    use fasditor_core::SyntaxKey;
    let key = match kind {
        FileIcon::Html => Some(SyntaxKey::Tag),
        FileIcon::Css => Some(SyntaxKey::Function),
        FileIcon::JavaScript => Some(SyntaxKey::Constant),
        FileIcon::TypeScript => Some(SyntaxKey::Type),
        FileIcon::Python => Some(SyntaxKey::Operator),
        FileIcon::Xml => Some(SyntaxKey::String),
        FileIcon::Php => Some(SyntaxKey::Property),
        FileIcon::Json => Some(SyntaxKey::Number),
        FileIcon::Markdown => Some(SyntaxKey::Heading),
        FileIcon::Image => Some(SyntaxKey::Property),
        FileIcon::Video => Some(SyntaxKey::Constant),
        FileIcon::Audio => Some(SyntaxKey::Keyword),
        FileIcon::Font => Some(SyntaxKey::Type),
        FileIcon::Config => Some(SyntaxKey::Function),
        FileIcon::Git => Some(SyntaxKey::Constant),
        FileIcon::Readme => Some(SyntaxKey::Heading),
        FileIcon::License => Some(SyntaxKey::Type),
        FileIcon::Text | FileIcon::Unsupported => None,
    };
    if let Some(key) = key {
        return crate::theme::to_rgba(theme.syntax_color(key).color);
    }
    match kind {
        FileIcon::Unsupported => crate::theme::to_rgba(theme.ui.error),
        _ => crate::theme::to_rgba(theme.ui.text_muted),
    }
}

struct TreeNode {
    path: PathBuf,
    name: String,
    is_dir: bool,
    expanded: bool,
    children: Option<Vec<TreeNode>>,
}

fn find_node<'a>(nodes: &'a [TreeNode], path: &Path) -> Option<&'a TreeNode> {
    for node in nodes {
        if node.path == path {
            return Some(node);
        }
        if let Some(children) = &node.children
            && let Some(found) = find_node(children, path)
        {
            return Some(found);
        }
    }
    None
}

fn find_node_mut<'a>(nodes: &'a mut [TreeNode], path: &Path) -> Option<&'a mut TreeNode> {
    for node in nodes {
        if node.path == path {
            return Some(node);
        }
        if let Some(children) = &mut node.children
            && let Some(found) = find_node_mut(children, path)
        {
            return Some(found);
        }
    }
    None
}

/// Carry expanded state (and already-loaded children) from old nodes
/// into fresh nodes with matching paths, so reloading one tree level
/// (root rename/delete/create, or a folder's reload) never collapses
/// folders the user opened. Expanded folders whose children were
/// never loaded are queued in `to_load` so their level still loads.
fn carry_expansion(old: &mut [TreeNode], nodes: &mut [TreeNode], to_load: &mut Vec<PathBuf>) {
    for node in nodes {
        let Some(position) = old.iter().position(|old| old.path == node.path) else {
            continue;
        };
        let old = &mut old[position];
        if old.expanded {
            node.expanded = true;
            node.children = old.children.take();
            if node.children.is_none() && !to_load.contains(&node.path) {
                to_load.push(node.path.clone());
            }
        }
    }
}

#[cfg(test)]
mod carry_expansion_tests {
    use super::*;

    fn node(path: &str, expanded: bool, children: Option<Vec<TreeNode>>) -> TreeNode {
        TreeNode {
            path: PathBuf::from(path),
            name: path.to_string(),
            is_dir: true,
            expanded,
            children,
        }
    }

    #[test]
    fn expanded_folder_keeps_state_and_loaded_children() {
        let mut old = vec![node("a", true, Some(vec![node("a/child", false, None)]))];
        let mut fresh = vec![node("a", false, None), node("b", false, None)];
        let mut to_load = Vec::new();
        carry_expansion(&mut old, &mut fresh, &mut to_load);
        assert!(fresh[0].expanded);
        assert_eq!(
            fresh[0].children.as_ref().map(|children| children.len()),
            Some(1)
        );
        assert!(!fresh[1].expanded);
        assert!(to_load.is_empty());
    }

    #[test]
    fn expanded_without_children_is_queued_for_load() {
        let mut old = vec![node("a", true, None)];
        let mut fresh = vec![node("a", false, None)];
        let mut to_load = vec![PathBuf::from("a")];
        carry_expansion(&mut old, &mut fresh, &mut to_load);
        assert!(fresh[0].expanded);
        // Already queued (e.g. by session restore): not duplicated.
        assert_eq!(to_load, vec![PathBuf::from("a")]);
    }

    #[test]
    fn collapsed_and_missing_paths_are_untouched() {
        let mut old = vec![node("a", false, Some(vec![node("a/x", true, None)]))];
        let mut fresh = vec![node("a", false, None), node("new", false, None)];
        let mut to_load = Vec::new();
        carry_expansion(&mut old, &mut fresh, &mut to_load);
        assert!(!fresh[0].expanded);
        assert!(fresh[0].children.is_none());
        assert!(to_load.is_empty());
    }
}

fn collect_expanded(nodes: &[TreeNode], out: &mut Vec<PathBuf>) {
    for node in nodes {
        if node.is_dir && node.expanded {
            out.push(node.path.clone());
            if let Some(children) = &node.children {
                collect_expanded(children, out);
            }
        }
    }
}

fn collapse_all(nodes: &mut [TreeNode]) {
    for node in nodes {
        node.expanded = false;
        if let Some(children) = &mut node.children {
            collapse_all(children);
        }
    }
}

/// Visible rows in display order: a node, then its children when expanded.
fn collect_visible<'a>(nodes: &'a [TreeNode], depth: usize, out: &mut Vec<(&'a TreeNode, usize)>) {
    for node in nodes {
        out.push((node, depth));
        if node.expanded
            && let Some(children) = &node.children
        {
            collect_visible(children, depth + 1, out);
        }
    }
}

/// Number of visible rows (same traversal as `collect_visible`, count only).
fn count_visible(nodes: &[TreeNode]) -> usize {
    nodes
        .iter()
        .map(|node| {
            1 + if node.expanded {
                node.children.as_deref().map(count_visible).unwrap_or(0)
            } else {
                0
            }
        })
        .sum()
}

/// Shaped width of one run of UI text at `size` px (prompt chrome is
/// measured, not guessed, when sizing the fields — see `prompt_avails`).
fn ui_text_width(window: &Window, text: &str, size: f32) -> f32 {
    ui_text_width_w(window, text, size, gpui::FontWeight::NORMAL)
}

/// `ui_text_width` at an explicit weight (the menu titles measure at
/// SemiBold, the weight they actually render at).
fn ui_text_width_w(window: &Window, text: &str, size: f32, weight: gpui::FontWeight) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut font = gpui::font(crate::font::UI_FAMILY);
    font.weight = weight;
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(
                gpui::SharedString::from(text.to_string()),
                gpui::px(size),
                &[run],
                None,
            )
            .width,
    )
}

/// Caption of the Input-mode prompt for an action (also used to
/// measure the label when sizing the field).
fn input_caption(action: Option<&PromptAction>) -> &'static str {
    match action {
        Some(PromptAction::NewFile(_)) => "File Name:",
        Some(PromptAction::NewFolder(_)) => "Folder Name:",
        Some(PromptAction::Rename(_)) => "New Name:",
        _ => "Go to Line:",
    }
}

/// First visible character of a field slice. Derived purely from the
/// stored scroll (`view_start`), the caret and the budget, so the
/// render can never freeze the slice while the caret runs past it.
/// Like a normal single-line input, the caret rides at the slice's
/// right edge while typing (the slice stays full), and snaps to the
/// start when it moves before it (Home, click, backspace walk-back).
fn slice_start(view_start: usize, caret: usize, avail: usize, len: usize) -> usize {
    let avail = avail.max(1);
    let mut start = view_start.min(len);
    if caret < start {
        start = caret;
    } else if caret >= start.saturating_add(avail) {
        start = (caret + 1).saturating_sub(avail);
    }
    start.min(len)
}

#[cfg(test)]
mod prompt_slice_tests {
    use super::slice_start;

    #[test]
    fn caret_past_a_frozen_start_pulls_the_slice_along() {
        // view_start stuck at 0 (the reported freeze): typing to char
        // 62 with a 34-char budget must still show the caret inside,
        // riding at the slice's right edge (normal-input behaviour).
        let start = slice_start(0, 62, 34, 62);
        assert_eq!(start, 63 - 34);
        assert_eq!(62 - start, 33);
    }

    #[test]
    fn caret_inside_keeps_the_stored_start() {
        assert_eq!(slice_start(10, 20, 34, 100), 10);
        assert_eq!(slice_start(10, 43, 34, 100), 10);
        // Crossing the right edge scrolls by exactly one character.
        assert_eq!(slice_start(10, 44, 34, 100), 11);
    }

    #[test]
    fn caret_before_start_snaps_back() {
        assert_eq!(slice_start(10, 3, 34, 100), 3);
        assert_eq!(slice_start(10, 0, 34, 100), 0);
    }

    #[test]
    fn short_text_never_scrolls() {
        assert_eq!(slice_start(0, 5, 34, 5), 0);
        assert_eq!(slice_start(9, 5, 34, 5), 5);
    }
}

/// One prompt-bar text field: contents plus caret/selection as char indices
/// (`anchor` is the fixed end while extending, `caret` the moving end).
#[derive(Clone, Default)]
struct FieldState {
    text: String,
    caret: usize,
    anchor: usize,
    /// First visible char (the field shows a slice around the caret).
    view_start: usize,
}

impl FieldState {
    fn new(text: String) -> FieldState {
        let caret = text.chars().count();
        FieldState {
            text,
            caret,
            anchor: caret,
            view_start: 0,
        }
    }

    fn sel_range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// Scroll the visible slice so the caret stays comfortably inside it.
    fn ensure_visible(&mut self, avail_chars: usize) {
        let avail = avail_chars.max(1);
        // A normal single-line input: while typing, the caret rides at
        // the right edge of the visible slice and the slice stays full
        // (no mid-field anchor that visibly jumps and regrows).
        if self.caret < self.view_start {
            self.view_start = self.caret;
        } else if self.caret >= self.view_start + avail {
            self.view_start = self.caret + 1 - avail;
        }
        if self.view_start > self.caret {
            self.view_start = self.caret;
        }
    }

    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    /// Replace the selection with `insert` and collapse the caret after it.
    fn replace_selection(&mut self, insert: &str) {
        let range = self.sel_range();
        let mut chars = self.chars();
        let tail: Vec<char> = chars.drain(range.end..).collect();
        chars.truncate(range.start);
        chars.extend(insert.chars());
        let caret = chars.len();
        chars.extend(tail);
        self.text = chars.into_iter().collect();
        self.caret = caret;
        self.anchor = caret;
    }

    fn backspace(&mut self) {
        let range = self.sel_range();
        if range.start != range.end {
            self.replace_selection("");
            return;
        }
        if self.caret > 0 {
            self.anchor = self.caret - 1;
            self.replace_selection("");
        }
    }

    fn delete_forward(&mut self) {
        let range = self.sel_range();
        if range.start != range.end {
            self.replace_selection("");
            return;
        }
        if self.caret < self.text.chars().count() {
            self.anchor = self.caret + 1;
            self.replace_selection("");
        }
    }

    fn move_left(&mut self, word: bool, extend: bool) {
        if !extend && self.anchor != self.caret {
            let at = self.sel_range().start;
            self.caret = at;
            self.anchor = at;
            return;
        }
        self.caret = if word {
            word_left_index(&self.chars(), self.caret)
        } else {
            self.caret.saturating_sub(1)
        };
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn move_right(&mut self, word: bool, extend: bool) {
        if !extend && self.anchor != self.caret {
            let at = self.sel_range().end;
            self.caret = at;
            self.anchor = at;
            return;
        }
        self.caret = if word {
            word_right_index(&self.chars(), self.caret)
        } else {
            (self.caret + 1).min(self.text.chars().count())
        };
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn move_home(&mut self, extend: bool) {
        self.caret = 0;
        if !extend {
            self.anchor = 0;
        }
    }

    fn move_end(&mut self, extend: bool) {
        self.caret = self.text.chars().count();
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.chars().count();
    }
}

fn is_field_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_left_index(chars: &[char], mut pos: usize) -> usize {
    while pos > 0 && !is_field_word_char(chars[pos - 1]) {
        pos -= 1;
    }
    while pos > 0 && is_field_word_char(chars[pos - 1]) {
        pos -= 1;
    }
    pos
}

fn word_right_index(chars: &[char], mut pos: usize) -> usize {
    while pos < chars.len() && !is_field_word_char(chars[pos]) {
        pos += 1;
    }
    while pos < chars.len() && is_field_word_char(chars[pos]) {
        pos += 1;
    }
    pos
}

/// UTF-16 offset to char index in `text`, clamped.
fn str_utf16_to_char(text: &str, offset: usize) -> usize {
    let mut units = 0usize;
    for (index, c) in text.char_indices() {
        if units >= offset {
            return text[..index].chars().count();
        }
        units += c.len_utf16();
    }
    text.chars().count()
}

/// Char index to UTF-16 offset in `text`, clamped.
fn str_char_to_utf16(text: &str, index: usize) -> usize {
    text.chars().take(index).map(|c| c.len_utf16()).sum()
}

/// What the currently open prompt does on confirm.
#[derive(Clone)]
enum PromptAction {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    GoToLine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Input,
    Find,
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptFieldKind {
    Input,
    Search,
    Replace,
}

/// The open prompt bar's full state. Find fields and toggles are written back
/// to [`Editor::find_memory`] on close so the last query survives reopening.
struct PromptState {
    kind: PromptKind,
    action: Option<PromptAction>,
    input: FieldState,
    find: FieldState,
    replace: FieldState,
    active: PromptFieldKind,
    error: Option<String>,
    match_case: bool,
    regex: bool,
    whole_word: bool,
    matches: Arc<Vec<Range<usize>>>,
    current_match: Option<usize>,
    search_error: Option<String>,
    /// (tab id, buffer revision, query, match_case, regex, whole_word) the
    /// current matches were computed from; a mismatch triggers a recompute.
    snapshot: Option<(u64, u64, String, bool, bool, bool)>,
    /// Bumped on every query edit; the debounce timer only recomputes
    /// matches when its captured generation is still current.
    refresh_gen: u64,
}

impl PromptState {
    fn field_mut(&mut self) -> &mut FieldState {
        match self.active {
            PromptFieldKind::Input => &mut self.input,
            PromptFieldKind::Search => &mut self.find,
            PromptFieldKind::Replace => &mut self.replace,
        }
    }

    fn field(&self) -> &FieldState {
        match self.active {
            PromptFieldKind::Input => &self.input,
            PromptFieldKind::Search => &self.find,
            PromptFieldKind::Replace => &self.replace,
        }
    }
}

#[derive(Clone, Copy)]
enum ModalButton {
    Save,
    Discard,
    Cancel,
}

/// A modified tab awaiting close confirmation in the modal.
struct PendingClose {
    tab_id: u64,
    error: Option<String>,
}

/// One action in the sidebar context menu.
#[derive(Clone, Copy)]
enum ContextMenuAction {
    Rename,
    Reveal,
    CopyPath,
    NewFile,
    NewFolder,
    Delete,
}

/// A file or folder awaiting delete confirmation in the modal.
struct PendingDelete {
    path: PathBuf,
    is_dir: bool,
    error: Option<String>,
}

/// A modified tab awaiting revert confirmation in the modal.
struct PendingRevert {
    tab_id: u64,
    error: Option<String>,
}

/// One transient status-bar message. `seq` identifies the latest message
/// so an older expiry timer cannot clear a newer one.
struct StatusMessage {
    text: String,
    seq: u64,
    is_error: bool,
}

/// The open sidebar context menu: the row it belongs to and where (in
/// window coordinates) the right-click happened.
struct ContextMenuState {
    path: PathBuf,
    is_dir: bool,
    x: f32,
    y: f32,
}

/// The last find/replace query and toggles, remembered while the app runs.
#[derive(Clone, Default)]
struct FindMemory {
    find: FieldState,
    replace: FieldState,
    match_case: bool,
    regex: bool,
    whole_word: bool,
}

/// Live validation for a new name inside `dir`: name rules, then existence.
fn input_error_for_new(dir: &Path, name: &str) -> Option<String> {
    if let Err(message) = validate_name(name) {
        return Some(message);
    }
    if dir.join(name).exists() {
        return Some("A file or folder with that name already exists.".to_string());
    }
    None
}

/// Parse "line" or "line:column" (both 1-based). `None` when malformed.
fn parse_line_col(text: &str) -> Option<(usize, usize)> {
    let mut parts = text.split(':');
    let line: usize = parts.next()?.trim().parse().ok()?;
    if line == 0 {
        return None;
    }
    match parts.next() {
        None => Some((line, 1)),
        Some(col) => {
            if parts.next().is_some() {
                return None;
            }
            let col: usize = col.trim().parse().ok()?;
            if col == 0 {
                return None;
            }
            Some((line, col))
        }
    }
}

/// The user's home directory (Save As default), without the deprecated
/// std helper. Empty path when neither variable is set.
fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Spawn the system terminal in `dir`. Paths and flags go through
/// `Command` arguments only (never a shell command string).
#[cfg(windows)]
fn spawn_terminal(dir: &Path) -> std::io::Result<()> {
    // Classic Command Prompt in a NEW window, in the folder itself.
    // Launching through conhost.exe forces the classic console host even
    // when Windows Terminal is the default terminal app (a plain cmd.exe
    // spawn would silently open inside an existing terminal window).
    if std::process::Command::new("conhost.exe")
        .arg("cmd.exe")
        .current_dir(dir)
        .spawn()
        .is_ok()
    {
        return Ok(());
    }
    std::process::Command::new("cmd.exe")
        .current_dir(dir)
        .spawn()
        .map(|_| ())
}

/// Open `dir` itself in the OS file manager. (Revealing a folder instead
/// would select it inside its parent window, which reads as "wrong
/// folder opened".)
#[cfg(windows)]
fn open_folder_window(dir: &Path) -> std::io::Result<()> {
    std::process::Command::new("explorer")
        .arg(dir)
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
fn open_folder_window(dir: &Path) -> std::io::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(|_| ())
}

/// Spawn a common Linux terminal in `dir` (first one found wins).
#[cfg(not(windows))]
fn spawn_terminal(dir: &Path) -> std::io::Result<()> {
    let mut last_error: Option<std::io::Error> = None;
    for prog in [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "alacritty",
        "kitty",
        "wezterm",
        "foot",
        "st",
    ] {
        let mut command = std::process::Command::new(prog);
        command.current_dir(dir);
        if prog == "gnome-terminal" || prog == "alacritty" {
            command.arg("--working-directory").arg(dir);
        } else if prog == "kitty" {
            command.arg("--directory").arg(dir);
        }
        match command.spawn() {
            Ok(_) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error
        .unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no terminal found")))
}

/// Short user-facing message for a failed prompt-started file operation.
fn prompt_error_of(error: &FileError) -> String {
    match error {
        FileError::InvalidName(message) => message.clone(),
        FileError::Io(io) if io.kind() == std::io::ErrorKind::AlreadyExists => {
            "A file or folder with that name already exists.".to_string()
        }
        other => other.to_string(),
    }
}

/// Immutable copy of what the paint pass needs, taken once per frame.
pub struct EditorState {
    pub scroll_line: usize,
    /// First visible wrapped segment within `scroll_line` (word wrap only).
    pub scroll_seg: usize,
    pub scroll_x: f32,
}

/// One editor group (column): its own tabs, active tab, strip scroll and
/// last painted size. There is always at least one group.
struct Group {
    tabs: Vec<Tab>,
    /// Index into `tabs`; meaningless when `tabs` is empty.
    active: usize,
    tab_scroll_x: f32,
    viewport: (f32, f32),
    /// Flex weight for the column width (1.0 = equal share); adjusted by
    /// dragging the divider to the group's left.
    width_weight: f32,
    /// Painted total width of this group's tab items, recorded by the
    /// strip row's prepaint listener so scroll clamping is exact.
    strip_width: std::rc::Rc<std::cell::Cell<f32>>,
}

impl Group {
    fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            tab_scroll_x: 0.0,
            viewport: (0.0, 0.0),
            width_weight: 1.0,
            strip_width: std::rc::Rc::new(std::cell::Cell::new(0.0)),
        }
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn document(&self) -> Option<&Document> {
        match self.active_tab().map(|tab| &tab.state) {
            Some(TabState::Ready(document)) => Some(document),
            _ => None,
        }
    }
}

/// Which auto-hide scrollbar a kind refers to: the sidebar tree, or an
/// editor column's vertical / horizontal bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollbarKind {
    Sidebar,
    EditorV(usize),
    EditorH(usize),
}

impl ScrollbarKind {
    fn slot(self) -> usize {
        match self {
            ScrollbarKind::Sidebar => 0,
            ScrollbarKind::EditorV(_) => 1,
            ScrollbarKind::EditorH(_) => 2,
        }
    }
}

/// An in-progress scrollbar drag: mouse position and scroll value at
/// grab time; moves map the delta through the track ratio.
#[derive(Clone, Copy)]
struct ScrollbarDrag {
    kind: ScrollbarKind,
    start_pos: f32,
    start_scroll: f32,
}

/// Thumb (offset, length) in px along each track; `None` when the
/// content fits the viewport and no bar is needed.
pub(crate) struct EditorScrollbarGeometry {
    pub vertical: Option<(f32, f32)>,
    pub horizontal: Option<(f32, f32)>,
}

/// Visual thumb width/height; the hit strip is wider.
pub(crate) const SCROLLBAR_THICKNESS: f32 = 6.0;
const SCROLLBAR_HIT: f32 = 12.0;
const SCROLLBAR_MIN_THUMB: f32 = 24.0;
/// How long a scrollbar stays after the last scroll/hover before hiding
/// (one finite timer per wake, the DECISIONS 0005 pattern).
const SCROLLBAR_HIDE_MS: u64 = 1200;

/// Plain-text tooltip view (title-bar split icon at the group limit).
struct TextTooltip {
    text: gpui::SharedString,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
}

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("text-tooltip")
            .px_2()
            .py_1()
            .bg(self.bg)
            .text_size(gpui::px(12.0))
            .text_color(self.fg)
            .child(self.text.clone())
    }
}

#[derive(Default)]
struct GitStatusState {
    /// Dirty files and their ancestor folders for the open project root.
    index: GitStatusIndex,
    /// Path of the project root relative to the repo root (`"sub/"` or
    /// empty at the repo root), cached after the first check so refreshes
    /// only run one git process.
    prefix: Option<String>,
    /// `None` until checked, then whether this folder is inside a repo.
    is_repo: Option<bool>,
    /// Incremented when the folder changes so stale results are ignored.
    folder_seq: u64,
    /// One background check at a time; a request while running reruns once.
    running: bool,
    rerun: bool,
}

pub struct Editor {
    /// Editor groups, left to right (at most 3).
    groups: Vec<Group>,
    /// Index into `groups`.
    active_group: usize,
    next_tab_id: u64,
    pub focus_handle: FocusHandle,
    /// The embedded editor font and its measured monospace advance.
    pub font: EditorFont,
    /// Live code font size in px (zoom); persisted in settings.
    pub font_size: f32,
    /// Active theme; the paint pass reads its UI colors each frame.
    pub theme: Arc<Theme>,
    /// Which built-in theme is active (both are kept loaded for switching).
    theme_kind: ThemeKind,
    /// Persisted user preferences; written back whenever one changes.
    settings: Settings,
    dark_theme: Arc<Theme>,
    light_theme: Arc<Theme>,
    /// Themes loaded from the themes folder, sorted by name.
    user_themes: Vec<crate::theme::UserTheme>,
    /// File name of the active user theme, when one is active (then
    /// `theme_kind` describes that theme's type, not a built-in pick).
    active_user_theme: Option<String>,
    /// Viewport size in logical pixels, refreshed every paint.
    pub viewport: (f32, f32),
    /// Whole-window size in logical pixels, refreshed every render
    /// (the per-group viewport mirror overwrites `viewport` at paint).
    pub window_size: (f32, f32),
    /// Shaped-line cache for the visible lines, keyed by text hash + font size.
    pub line_cache: std::collections::HashMap<u64, gpui::ShapedLine>,
    /// Last title pushed to the window, so the platform call happens only
    /// when the title actually changes.
    title_cache: Option<String>,
    /// Sidebar: project folder root and its lazily loaded tree.
    project_root: Option<PathBuf>,
    /// Lazy git status badges; touched only by folder/save/file events.
    git: GitStatusState,
    /// Keeps the window activation observer alive; regaining focus refreshes
    /// the tree and git badges after external filesystem changes.
    _window_activation: Option<gpui::Subscription>,
    /// Coalesces external tree refreshes triggered by activation/hover.
    tree_refresh_seq: u64,
    tree_refreshing: bool,
    tree_refresh_again: bool,
    tree_roots: Vec<TreeNode>,
    /// Whether the root listing has arrived (`tree_roots` is meaningful).
    tree_loaded: bool,
    /// Highlighted sidebar row; also decides the target folder for new items.
    selected_path: Option<PathBuf>,
    /// First visible tree row (sidebar scroll offset, in rows).
    tree_scroll_line: usize,
    /// Sidebar list's laid-out height in px, recorded by the body
    /// row's prepaint listener. Visible-row counts derive from this
    /// (falling back to a viewport estimate before first paint), so
    /// wheel clamp, render window, and thumb geometry agree.
    sidebar_list_height: std::rc::Rc<std::cell::Cell<f32>>,
    sidebar_visible: bool,
    sidebar_width: f32,
    divider_dragging: bool,
    /// Anchor char index while a mouse drag extends the selection.
    drag_anchor: Option<usize>,
    /// The open prompt bar, when any.
    prompt: Option<PromptState>,
    /// Whether keyboard/IME input currently goes to the prompt bar
    /// (false after clicking into the editor while it stays open).
    prompt_active_input: bool,
    /// Focus handle for the prompt bar's input area.
    prompt_handle: FocusHandle,
    /// Last find/replace query + toggles, remembered while the app runs.
    find_memory: FindMemory,
    /// Modified tab whose close is awaiting confirmation in the modal.
    pending_close: Option<PendingClose>,
    /// Focus handle for the confirmation modal.
    modal_handle: FocusHandle,
    /// Set when a save completes without a Window at hand; the next render
    /// (which has one) returns focus to the editor.
    refocus_editor: bool,
    /// Tab whose modified-dot is being hovered (hover swaps dot for ×).
    hovered_close_tab: Option<u64>,
    /// Tab-bar holder / sidebar header icon button under the mouse
    /// (drives the VS Code-style hover box; `.hover()` styles alone
    /// do not fire reliably on these divs, same as the menu pills).
    hovered_toolbar_button: Option<&'static str>,
    /// Sidebar tree row under the mouse (drives the row hover
    /// highlight; path-keyed so scrolling cannot stale it).
    hovered_tree_path: Option<PathBuf>,
    /// The open sidebar context menu, when any.
    context_menu: Option<ContextMenuState>,
    /// File/folder whose delete awaits confirmation in the modal.
    pending_delete: Option<PendingDelete>,
    /// Modified tab whose revert awaits confirmation in the modal.
    pending_revert: Option<PendingRevert>,
    /// Latest status-bar message, when any (auto-expires via a timer task).
    status_message: Option<StatusMessage>,
    status_seq: u64,
    /// Running live server, when started from the status bar.
    live_server: Option<crate::live_server::LiveServer>,
    /// Expanded folders awaiting restore as tree levels arrive.
    pending_expand: Vec<PathBuf>,
    /// (scroll_line, caret) to apply when a restored tab finishes loading.
    tab_restore: std::collections::HashMap<u64, (usize, usize)>,
    /// Last seen window rectangle (refreshed every render), for session saves.
    window_bounds: Option<fasditor_core::SessionWindow>,
    /// False in `--new-window` instances: they start blank and do
    /// not persist `session.json` during their life (see
    /// StartupData::fresh_window); they write once on close.
    persist_session: bool,
    /// The open title-bar menu, when any.
    open_menu: Option<MenuKind>,
    /// Title-bar menu currently under the mouse (drives the hover
    /// pill; GPUI hover styles alone do not fire on plain hover here).
    hovered_menu: Option<MenuKind>,
    /// Actual painted `(left, bottom)` edges of the five menu hover
    /// pills (window coordinates), refreshed every frame by each
    /// title's prepaint listener; the dropdown anchors to these.
    menu_pill_bounds: std::rc::Rc<[std::cell::Cell<(f32, f32)>; 5]>,
    /// Auto-hide scrollbar visibility (sidebar / editor vertical /
    /// editor horizontal), woken by scrolling or hover.
    sidebar_scrollbar_visible: bool,
    editor_scrollbar_v_visible: bool,
    editor_scrollbar_h_visible: bool,
    /// Per-kind wake generations; a hide timer only fires for its own.
    scrollbar_seqs: [u64; 3],
    /// Scrollbar currently under the mouse, if any.
    scrollbar_hover: Option<ScrollbarKind>,
    /// Scrollbar being dragged, if any.
    scrollbar_drag: Option<ScrollbarDrag>,
    /// Whether the Appearance flyout is shown (while View is open).
    appearance_open: bool,
    /// Whether the About modal is up.
    about_open: bool,
    /// Window close was requested; modified tabs are being confirmed one
    /// by one before the window actually closes.
    close_window_pending: bool,
    /// A save-completed close finished without a Window at hand; the next
    /// render continues the window-close sequence.
    resume_window_close: bool,
    /// Close All Files was requested; modified tabs are being confirmed
    /// one by one before the rest finish closing.
    close_all_pending: bool,
    /// A save-completed close-all step finished without a Window at hand.
    resume_close_all: bool,
    /// Last gutter-hover state, used only as a repaint trigger: chevrons
    /// paint from the live mouse position, but entering/leaving the gutter
    /// must request a repaint for them to appear or vanish.
    gutter_hover: bool,
    /// In-flight split-column divider drag, when any.
    group_drag: Option<GroupDrag>,
}

/// An in-progress drag of the divider between two groups.
struct GroupDrag {
    /// Index of the left group of the pair being resized.
    left: usize,
    start_x: f32,
    /// Left column width in px when the drag began.
    left_px: f32,
    /// Combined width in px of the pair when the drag began.
    pair_px: f32,
    /// Combined flex weight of the pair (preserved by the drag).
    pair_weight: f32,
}

/// One rendered menu row: a static command or a dynamic user-theme entry.
struct MenuItemRow<'a> {
    id: Option<CommandId>,
    label: &'a str,
    shortcut_label: &'a str,
    checked: bool,
    enabled: bool,
    in_flyout: bool,
    /// Row hosts a submenu (shows the › arrow instead of a shortcut).
    submenu: bool,
}

/// Startup data loaded once in main: preferences plus the last session.
pub struct StartupData {
    pub settings: Settings,
    pub session: fasditor_core::Session,
    /// True for instances started via File > New Window
    /// (`--new-window`): start blank (no session restore — the
    /// session passed is empty) and stay silent in `session.json`
    /// during their life, writing it once on close so the last
    /// window closed wins (see save_session_on_close).
    pub fresh_window: bool,
}

impl Editor {
    pub fn new(
        path: Option<PathBuf>,
        font: EditorFont,
        dark_theme: Arc<Theme>,
        light_theme: Arc<Theme>,
        startup: StartupData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let StartupData {
            settings,
            session,
            fresh_window,
        } = startup;
        // A saved theme wins; with none saved, follow the OS appearance.
        let theme_kind = settings.theme.unwrap_or_else(|| {
            if window.appearance() == gpui::WindowAppearance::Light {
                ThemeKind::Light
            } else {
                ThemeKind::Dark
            }
        });
        let sidebar_visible = settings.sidebar_visible;
        let sidebar_width = settings.sidebar_width;
        // The startup measurement is at FONT_SIZE; re-measure for a saved
        // zoom level so caret/scroll math matches the shaped text.
        let font_size = settings.font_size.clamp(FONT_MIN_SIZE, FONT_MAX_SIZE);
        let mut font = font;
        if (font_size - FONT_SIZE).abs() > f32::EPSILON {
            font.advance = crate::font::advance_at(cx, &font.family, font_size)
                .unwrap_or_else(|| font.advance * font_size / FONT_SIZE);
        }
        // User themes load before the active theme is picked so a saved
        // user theme can be restored; a missing file falls back to the
        // built-in choice above.
        let user_themes = crate::settings::themes_dir()
            .map(|dir| crate::theme::load_user_themes(&dir, &dark_theme, &light_theme))
            .unwrap_or_default();
        let (theme, theme_kind, active_user_theme) = match settings
            .theme_file
            .as_ref()
            .and_then(|file| user_themes.iter().position(|user| &user.file_name == file))
        {
            Some(index) => {
                let user = &user_themes[index];
                (
                    user.theme.clone(),
                    user.theme.kind,
                    Some(user.file_name.clone()),
                )
            }
            None => {
                let theme = match theme_kind {
                    ThemeKind::Dark => dark_theme.clone(),
                    ThemeKind::Light => light_theme.clone(),
                };
                (theme, theme_kind, None)
            }
        };
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut editor = Self {
            groups: vec![Group::new()],
            active_group: 0,
            next_tab_id: 1,
            focus_handle,
            font,
            font_size,
            theme,
            theme_kind,
            settings,
            dark_theme,
            light_theme,
            user_themes,
            active_user_theme,
            viewport: (0.0, 0.0),
            window_size: (0.0, 0.0),
            line_cache: std::collections::HashMap::new(),
            title_cache: None,
            project_root: None,
            git: GitStatusState::default(),
            _window_activation: None,
            tree_refresh_seq: 0,
            tree_refreshing: false,
            tree_refresh_again: false,
            tree_roots: Vec::new(),
            tree_loaded: false,
            selected_path: None,
            tree_scroll_line: 0,
            sidebar_list_height: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            sidebar_visible,
            sidebar_width,
            divider_dragging: false,
            drag_anchor: None,
            prompt: None,
            prompt_active_input: false,
            prompt_handle: cx.focus_handle(),
            find_memory: FindMemory::default(),
            pending_close: None,
            modal_handle: cx.focus_handle(),
            refocus_editor: false,
            hovered_close_tab: None,
            hovered_toolbar_button: None,
            hovered_tree_path: None,
            context_menu: None,
            pending_delete: None,
            pending_revert: None,
            status_message: None,
            status_seq: 0,
            live_server: None,
            pending_expand: Vec::new(),
            tab_restore: std::collections::HashMap::new(),
            window_bounds: None,
            persist_session: !fresh_window,
            open_menu: None,
            hovered_menu: None,
            menu_pill_bounds: std::rc::Rc::new([
                std::cell::Cell::new((0.0, 0.0)),
                std::cell::Cell::new((0.0, 0.0)),
                std::cell::Cell::new((0.0, 0.0)),
                std::cell::Cell::new((0.0, 0.0)),
                std::cell::Cell::new((0.0, 0.0)),
            ]),
            sidebar_scrollbar_visible: false,
            editor_scrollbar_v_visible: false,
            editor_scrollbar_h_visible: false,
            scrollbar_seqs: [0, 0, 0],
            scrollbar_hover: None,
            scrollbar_drag: None,
            appearance_open: false,
            about_open: false,
            close_window_pending: false,
            resume_window_close: false,
            close_all_pending: false,
            resume_close_all: false,
            gutter_hover: false,
            group_drag: None,
        };
        editor.restore_session(session, cx);
        // Sidebar starts closed and opens with a folder: visible only
        // when a project folder was restored (opening one later also
        // shows it, in open_folder). The toggle still works anytime.
        editor.sidebar_visible = editor.project_root.is_some();
        editor.settings.sidebar_visible = editor.sidebar_visible;
        // A startup argument may be a file (Open with) or a folder
        // (Explorer's "Open with Fasditor" on a folder): a folder
        // becomes the project root instead of a failed file open.
        if let Some(path) = path {
            if path.is_dir() {
                editor.open_folder(path, cx);
            } else {
                editor.open_path(path, cx);
            }
        }
        editor._window_activation =
            Some(cx.observe_window_activation(window, |this, _window, cx| {
                this.refresh_external_changes(cx);
            }));
        editor
    }

    /// Restore the previous session: project folder (with expanded
    /// folders re-opened as tree levels arrive), tabs per group with
    /// their scroll/caret, and the active group/tab. Files that have
    /// vanished since are skipped silently.
    fn restore_session(&mut self, session: fasditor_core::Session, cx: &mut Context<Self>) {
        if let Some(root) = &session.project_root
            && root.is_dir()
        {
            self.project_root = Some(root.clone());
            self.pending_expand = session.expanded.clone();
            self.load_tree_level(None, cx);
        }
        let mut groups: Vec<Group> = Vec::new();
        for session_group in &session.groups {
            let mut group = Group::new();
            for tab in &session_group.tabs {
                // Split copies may legitimately repeat a path across
                // groups; only missing files are skipped.
                if !tab.path.is_file() {
                    continue;
                }
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                if tab.scroll_line > 0 || tab.caret > 0 {
                    self.tab_restore.insert(id, (tab.scroll_line, tab.caret));
                }
                group.tabs.push(Tab {
                    id,
                    path: Some(tab.path.clone()),
                    state: TabState::Loading,
                });
                load_in_background(tab.path.clone(), id, cx);
            }
            if group.tabs.is_empty() {
                continue;
            }
            group.active = session_group.active.min(group.tabs.len() - 1);
            group.width_weight = session_group.weight;
            groups.push(group);
        }
        if !groups.is_empty() {
            self.groups = groups;
            self.active_group = session.active_group.min(self.groups.len() - 1);
            self.switch_group(self.active_group);
        }
        if self.project_root.is_some() {
            self.reset_git_status();
            self.refresh_git_status(cx);
        }
    }

    /// Snapshot the current state for `session.json` (see core::Session).
    fn current_session(&self) -> fasditor_core::Session {
        let groups = self
            .groups
            .iter()
            .map(|group| {
                let mut saved_active = 0;
                let mut tabs = Vec::new();
                for (index, tab) in group.tabs.iter().enumerate() {
                    // The active index counts persisted tabs only.
                    if index == group.active {
                        saved_active = tabs.len();
                    }
                    if let Some(path) = &tab.path {
                        let (scroll_line, caret) = match &tab.state {
                            TabState::Ready(document) => {
                                (document.scroll_line, document.selection.head())
                            }
                            _ => (0, 0),
                        };
                        tabs.push(fasditor_core::SessionTab {
                            path: path.clone(),
                            scroll_line,
                            caret,
                        });
                    }
                }
                if saved_active >= tabs.len() && !tabs.is_empty() {
                    saved_active = tabs.len() - 1;
                }
                fasditor_core::SessionGroup {
                    tabs,
                    active: saved_active,
                    weight: group.width_weight,
                }
            })
            .collect();
        let mut expanded = Vec::new();
        collect_expanded(&self.tree_roots, &mut expanded);
        fasditor_core::Session {
            project_root: self.project_root.clone(),
            groups,
            active_group: self.active_group,
            expanded,
            window: self.window_bounds.clone(),
        }
    }

    fn save_session_now(&mut self) {
        if !self.persist_session {
            return;
        }
        crate::settings::save_session(&self.current_session());
    }

    /// Session write as the window actually closes. Normal instances
    /// have been saving on every change and simply write once more
    /// with fresh bounds; fresh (`--new-window`) instances stay
    /// silent during their life and write exactly this once, so
    /// the last window closed is the session the next launch
    /// restores (owner ruling).
    fn save_session_on_close(&mut self) {
        crate::settings::save_session(&self.current_session());
    }

    /// Remember the window rectangle (called every render and before
    /// close) so session saves always carry current bounds.
    fn cache_window_bounds(&mut self, window: &Window) {
        let bounds = window.window_bounds();
        let (rect, maximized) = match bounds {
            gpui::WindowBounds::Windowed(rect) => (rect, false),
            gpui::WindowBounds::Maximized(rect) => (rect, true),
            gpui::WindowBounds::Fullscreen(rect) => (rect, false),
        };
        self.window_bounds = Some(fasditor_core::SessionWindow {
            x: f32::from(rect.origin.x),
            y: f32::from(rect.origin.y),
            width: f32::from(rect.size.width),
            height: f32::from(rect.size.height),
            maximized,
        });
    }

    /// Open `path` in a tab, or activate its existing tab when it is already
    /// open (a file lives in only one tab). The new tab becomes active.
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A file lives in only one tab, in whichever group has it.
        for group_index in 0..self.groups.len() {
            if let Some(index) = self.groups[group_index]
                .tabs
                .iter()
                .position(|tab| tab.path.as_deref() == Some(path.as_path()))
            {
                self.activate_tab(group_index, index, cx);
                return;
            }
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let group = self.group_mut();
        group.tabs.push(Tab {
            id,
            path: Some(path.clone()),
            state: TabState::Loading,
        });
        group.active = group.tabs.len() - 1;
        load_in_background(path, id, cx);
        self.save_session_now();
        cx.notify();
    }

    /// A fresh untitled tab (next free Untitled-N name, empty buffer).
    fn blank_tab(&mut self) -> Tab {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        Tab {
            id,
            path: None,
            state: TabState::Ready(Box::new(Document::blank(self.untitled_title()))),
        }
    }

    /// Open a new untitled tab and activate it.
    fn new_untitled(&mut self, cx: &mut Context<Self>) {
        let tab = self.blank_tab();
        let group = self.group_mut();
        group.tabs.push(tab);
        group.active = group.tabs.len() - 1;
        self.title_cache = None;
        self.scroll_caret_into_view();
        cx.notify();
    }

    fn untitled_title(&self) -> String {
        let taken: Vec<String> = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .filter_map(|tab| match &tab.state {
                TabState::Ready(document) => Some(document.shared().title.clone()),
                _ => None,
            })
            .collect();
        let mut n = 1;
        loop {
            let candidate = format!("Untitled-{n}");
            if !taken.contains(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    fn activate_tab(&mut self, group_index: usize, index: usize, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get_mut(group_index) else {
            return;
        };
        if index >= group.tabs.len() {
            return;
        }
        let changed = self.active_group != group_index || group.active != index;
        group.active = index;
        self.switch_group(group_index);
        if !changed {
            return;
        }
        self.title_cache = None;
        self.scroll_caret_into_view();
        self.save_session_now();
        cx.notify();
    }

    /// Ask to close a tab. A modified tab opens the confirmation modal
    /// instead — user data is never silently discarded.
    fn close_tab(
        &mut self,
        group_index: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .groups
            .get(group_index)
            .and_then(|group| group.tabs.get(index))
        else {
            return;
        };
        let (tab_id, modified) = match &tab.state {
            TabState::Ready(document) => (tab.id, document.history().is_modified()),
            _ => (tab.id, false),
        };
        if modified {
            self.pending_close = Some(PendingClose {
                tab_id,
                error: None,
            });
            window.focus(&self.modal_handle, cx);
            cx.notify();
            return;
        }
        self.remove_tab(group_index, index);
        cx.notify();
    }

    /// Remove a tab unconditionally (the modified check lives in `close_tab`
    /// and in the modal's Don't Save path). A group emptied this way is
    /// removed too, unless it is the only group left.
    fn remove_tab(&mut self, group_index: usize, index: usize) {
        let Some(group) = self.groups.get_mut(group_index) else {
            return;
        };
        if index >= group.tabs.len() {
            return;
        }
        group.tabs.remove(index);
        if group.tabs.is_empty() {
            group.active = 0;
        } else if index < group.active {
            group.active -= 1;
        } else if index == group.active {
            group.active = group.active.min(group.tabs.len() - 1);
        }
        let emptied = group.tabs.is_empty();
        if emptied && self.groups.len() > 1 {
            self.groups.remove(group_index);
            if group_index < self.active_group {
                self.active_group -= 1;
            } else if group_index == self.active_group {
                self.active_group = group_index.min(self.groups.len() - 1);
            }
        }
        if self.groups.len() == 1 {
            // A lone column fills the workspace; drop any split-era
            // weight so it cannot linger as a partial-width column.
            self.groups[0].width_weight = 1.0;
        }
        self.viewport = self.groups[self.active_group].viewport;
        self.title_cache = None;
        self.scroll_caret_into_view();
        self.save_session_now();
    }

    fn remove_tab_by_id(&mut self, tab_id: u64) {
        for group_index in 0..self.groups.len() {
            if let Some(index) = self.groups[group_index]
                .tabs
                .iter()
                .position(|tab| tab.id == tab_id)
            {
                self.remove_tab(group_index, index);
                return;
            }
        }
    }

    fn tab_document(&self, tab_id: u64) -> Option<&Document> {
        self.groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .find_map(|tab| match &tab.state {
                TabState::Ready(document) if tab.id == tab_id => Some(&**document),
                _ => None,
            })
    }

    fn cycle_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let group_index = self.active_group;
        let group = &self.groups[group_index];
        if group.tabs.len() < 2 {
            return;
        }
        let len = group.tabs.len() as isize;
        let next = (group.active as isize + step).rem_euclid(len) as usize;
        self.activate_tab(group_index, next, cx);
    }

    /// Split Right: a new group right of the active one (at most 3). With
    /// two or more tabs in the source group its active tab moves over
    /// (keeping undo history and unsaved state); otherwise the new group
    /// starts empty. The new group takes focus.
    /// A copy of a group's active tab for split view. The new view shares
    /// the same [`SharedFile`] (buffer, undo history, save state) and gets
    /// its own caret/scroll/fold state. `None` when the active tab is not
    /// ready (loading/error) or absent.
    fn duplicate_active_tab(&mut self, group_index: usize) -> Option<Tab> {
        let group = self.groups.get(group_index)?;
        let tab = group.tabs.get(group.active)?;
        let TabState::Ready(document) = &tab.state else {
            return None;
        };
        let copy = document.duplicate_view();
        let path = tab.path.clone();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        Some(Tab {
            id,
            path,
            state: TabState::Ready(Box::new(copy)),
        })
    }

    fn split_right(&mut self, cx: &mut Context<Self>) {
        if self.groups.len() >= 3 {
            self.set_status_message("Maximum 3 columns", false, cx);
            return;
        }
        let source = self.active_group;
        let mut new_group = Group::new();
        // Split opens a copy of the active tab in the new group
        // (file or untitled — the source tab stays where it is).
        // With no active tab the new group starts empty.
        if let Some(copy) = self.duplicate_active_tab(source) {
            new_group.tabs.push(copy);
        }
        self.groups.insert(source + 1, new_group);
        self.switch_group(source + 1);
        self.title_cache = None;
        self.save_session_now();
        cx.notify();
    }

    /// Ctrl+1/2/3: focus the nth group when it exists.
    fn focus_group_number(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.groups.len() {
            self.switch_group(index);
            self.scroll_caret_into_view();
            self.save_session_now();
            cx.notify();
        }
    }

    fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut Document> {
        self.groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
            .find_map(|tab| match &mut tab.state {
                TabState::Ready(document) if tab.id == id => Some(&mut **document),
                _ => None,
            })
    }

    /// Set the project folder and load its top level in the background.
    /// Open tabs are untouched.
    fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.project_root = Some(path);
        self.tree_roots = Vec::new();
        self.tree_loaded = false;
        self.selected_path = None;
        self.tree_scroll_line = 0;
        self.sidebar_visible = true;
        self.pending_expand.clear();
        self.reset_tree_refresh();
        self.reset_git_status();
        self.save_settings_now();
        self.save_session_now();
        self.load_tree_level(None, cx);
        self.refresh_git_status(cx);
        cx.notify();
    }

    /// Clear the sidebar (Close Folder). Tabs stay open.
    fn close_folder(&mut self, cx: &mut Context<Self>) {
        self.project_root = None;
        self.reset_tree_refresh();
        self.reset_git_status();
        self.tree_roots = Vec::new();
        self.tree_loaded = false;
        self.tree_scroll_line = 0;
        self.selected_path = None;
        self.save_session_now();
        cx.notify();
    }

    fn reset_tree_refresh(&mut self) {
        self.tree_refresh_seq = self.tree_refresh_seq.wrapping_add(1);
        self.tree_refreshing = false;
        self.tree_refresh_again = false;
    }

    /// Refresh external filesystem changes after a focus change or sidebar
    /// interaction: reload the tree and (when already known to be a repo)
    /// recheck git status. Still event-driven; nothing runs while idle.
    fn refresh_external_changes(&mut self, cx: &mut Context<Self>) {
        self.refresh_tree_from_disk(cx);
        if self.git.is_repo == Some(true) {
            self.refresh_git_status(cx);
        }
    }

    /// Reload the root and every already-expanded tree level off the UI
    /// thread. Triggered only by focus changes or sidebar interactions, to
    /// pick up external create/delete/rename/paste operations without a
    /// watcher.
    fn refresh_tree_from_disk(&mut self, cx: &mut Context<Self>) {
        if !self.tree_loaded || self.project_root.is_none() {
            return;
        }
        if self.tree_refreshing {
            self.tree_refresh_again = true;
            return;
        }
        let Some(root) = self.project_root.clone() else {
            return;
        };
        let mut expanded = Vec::new();
        collect_expanded(&self.tree_roots, &mut expanded);
        expanded.retain(|path| {
            find_node(&self.tree_roots, path).is_some_and(|node| node.children.is_some())
        });
        self.tree_refreshing = true;
        let seq = self.tree_refresh_seq;
        cx.spawn(async move |this, cx| {
            let levels = cx
                .background_spawn(async move {
                    let mut levels = Vec::with_capacity(expanded.len() + 1);
                    levels.push((None, list_dir(&root).ok()));
                    for dir in expanded {
                        let entries = list_dir(&dir).ok();
                        levels.push((Some(dir), entries));
                    }
                    levels
                })
                .await;
            this.update(cx, |view, cx| view.apply_tree_refresh(seq, levels, cx))
                .ok();
        })
        .detach();
    }

    fn apply_tree_refresh(
        &mut self,
        seq: u64,
        levels: Vec<(Option<PathBuf>, Option<Vec<DirEntryInfo>>)>,
        cx: &mut Context<Self>,
    ) {
        if seq != self.tree_refresh_seq {
            return;
        }
        self.tree_refreshing = false;
        for (parent, entries) in levels {
            if let Some(entries) = entries {
                self.apply_tree_entries(parent, entries, cx);
            }
        }
        if self.tree_refresh_again {
            self.tree_refresh_again = false;
            self.refresh_tree_from_disk(cx);
        }
    }

    /// Invalidate any cached git state for the previous folder.
    fn reset_git_status(&mut self) {
        self.git.folder_seq = self.git.folder_seq.wrapping_add(1);
        self.git.index = GitStatusIndex::default();
        self.git.prefix = None;
        self.git.is_repo = None;
        self.git.rerun = false;
    }

    /// Check/recheck git status off the UI thread. Called only for explicit
    /// events (folder open, save, sidebar file operations); non-repo folders
    /// and folders without git return immediately after the first check.
    fn refresh_git_status(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.project_root.clone() else {
            return;
        };
        if self.git.is_repo == Some(false) {
            return;
        }
        if self.git.running {
            self.git.rerun = true;
            return;
        }
        self.git.running = true;
        let seq = self.git.folder_seq;
        let prefix = self.git.prefix.clone();
        cx.spawn(async move |this, cx| {
            let probe_root = root;
            let result = cx
                .background_spawn(async move { read_git_status(&probe_root, prefix) })
                .await;
            this.update(cx, |view, cx| view.apply_git_status(seq, result, cx))
                .ok();
        })
        .detach();
    }

    fn apply_git_status(
        &mut self,
        seq: u64,
        result: Option<(String, Vec<GitEntry>)>,
        cx: &mut Context<Self>,
    ) {
        self.git.running = false;
        if seq == self.git.folder_seq {
            let next = match result {
                Some((prefix, entries)) => {
                    let index = self
                        .project_root
                        .as_deref()
                        .map(|root| GitStatusIndex::from_entries(root, &entries))
                        .unwrap_or_default();
                    self.git.prefix = Some(prefix);
                    self.git.is_repo = Some(true);
                    index
                }
                None => {
                    self.git.prefix = None;
                    self.git.is_repo = Some(false);
                    GitStatusIndex::default()
                }
            };
            let changed = next != self.git.index;
            self.git.index = next;
            if changed {
                cx.notify();
            }
        }
        if self.git.rerun {
            self.git.rerun = false;
            self.refresh_git_status(cx);
        }
    }

    /// List one directory level off the UI thread (`None` = project root).
    /// The project root itself also means the root level: its children live
    /// in `tree_roots`, not in a node, so `Some(root)` must normalize to
    /// `None` or the fresh entries would be dropped on apply.
    fn load_tree_level(&mut self, parent: Option<PathBuf>, cx: &mut Context<Self>) {
        let parent = match parent {
            Some(dir) if self.project_root.as_deref() == Some(dir.as_path()) => None,
            other => other,
        };
        let Some(dir) = parent.clone().or_else(|| self.project_root.clone()) else {
            return;
        };
        let shown = dir.clone();
        cx.spawn(async move |this, cx| {
            let entries = cx.background_spawn(async move { list_dir(&dir) }).await;
            let entries = match entries {
                Ok(entries) => entries,
                Err(error) => {
                    eprintln!("Fasditor: could not list {}: {error}", shown.display());
                    Vec::new()
                }
            };
            this.update(cx, |view, cx| view.apply_tree_entries(parent, entries, cx))
                .ok();
        })
        .detach();
    }

    fn apply_tree_entries(
        &mut self,
        parent: Option<PathBuf>,
        entries: Vec<DirEntryInfo>,
        cx: &mut Context<Self>,
    ) {
        let mut nodes: Vec<TreeNode> = entries
            .into_iter()
            .map(|entry| TreeNode {
                path: entry.path,
                name: entry.name,
                is_dir: entry.is_dir,
                expanded: false,
                children: None,
            })
            .collect();
        // Session restore: folders expanded last time open again (and
        // load their level) as soon as they appear in the tree.
        let mut to_load: Vec<PathBuf> = Vec::new();
        for node in &mut nodes {
            if node.is_dir && self.pending_expand.contains(&node.path) {
                node.expanded = true;
                to_load.push(node.path.clone());
            }
        }
        self.pending_expand.retain(|path| !to_load.contains(path));
        match parent {
            None => {
                let mut old_roots = std::mem::take(&mut self.tree_roots);
                carry_expansion(&mut old_roots, &mut nodes, &mut to_load);
                self.tree_roots = nodes;
                self.tree_loaded = true;
            }
            Some(parent) => {
                if let Some(node) = find_node_mut(&mut self.tree_roots, &parent) {
                    if let Some(mut old_children) = node.children.take() {
                        carry_expansion(&mut old_children, &mut nodes, &mut to_load);
                    }
                    node.children = Some(nodes);
                }
            }
        }
        for path in to_load {
            self.load_tree_level(Some(path), cx);
        }
        cx.notify();
    }

    /// A sidebar row was clicked: folders toggle (loading children on first
    /// expand), files open in their tab.
    fn click_node(&mut self, path: PathBuf, is_dir: bool, cx: &mut Context<Self>) {
        self.selected_path = Some(path.clone());
        if !is_dir {
            self.open_path(path, cx);
            return;
        }
        let mut load = false;
        if let Some(node) = find_node_mut(&mut self.tree_roots, &path) {
            node.expanded = !node.expanded;
            load = node.expanded && node.children.is_none();
        }
        if load {
            self.load_tree_level(Some(path), cx);
        }
        self.save_session_now();
        cx.notify();
    }

    /// Open the context menu for a sidebar row. Right-clicking selects the
    /// row (so Rename / New File in here act on it) without opening folders
    /// or files.
    fn open_context_menu(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_path = Some(path.clone());
        self.context_menu = Some(ContextMenuState {
            path,
            is_dir,
            x: f32::from(position.x),
            y: f32::from(position.y),
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn close_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Run one context-menu action. The menu always closes; prompt-based
    /// actions reopen focus on the prompt bar via `show_prompt`.
    fn context_menu_action(
        &mut self,
        action: ContextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context_menu.take() else {
            return;
        };
        match action {
            ContextMenuAction::Rename => self.open_rename(window, cx),
            ContextMenuAction::NewFile => self.open_new_file(window, cx),
            ContextMenuAction::NewFolder => self.open_new_folder(window, cx),
            ContextMenuAction::Reveal => {
                window.focus(&self.focus_handle, cx);
                cx.reveal_path(&menu.path);
                cx.notify();
            }
            ContextMenuAction::CopyPath => {
                cx.write_to_clipboard(ClipboardItem::new_string(menu.path.display().to_string()));
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            ContextMenuAction::Delete => {
                self.pending_delete = Some(PendingDelete {
                    path: menu.path,
                    is_dir: menu.is_dir,
                    error: None,
                });
                window.focus(&self.modal_handle, cx);
                cx.notify();
            }
        }
    }

    /// Move the pending file/folder to the Recycle Bin on a background
    /// thread (the only delete path in the app; never permanent).
    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_delete else {
            return;
        };
        let path = pending.path.clone();
        let shown = path.clone();
        let is_dir = pending.is_dir;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { trash::delete(&path) })
                .await;
            this.update(cx, |view, cx| {
                view.apply_delete_result(shown, is_dir, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn cancel_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_delete = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Apply a finished trash operation. On failure the modal stays open
    /// with the error; on success every tab under the path closes (the
    /// modal warns first when a tab has unsaved changes) and the tree
    /// reloads.
    fn apply_delete_result(
        &mut self,
        path: PathBuf,
        _is_dir: bool,
        result: Result<(), trash::Error>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Err(error) => {
                eprintln!(
                    "Fasditor: could not move {} to the Recycle Bin: {error}",
                    path.display()
                );
                if let Some(pending) = &mut self.pending_delete {
                    pending.error =
                        Some(format!("Could not move it to the Recycle Bin. ({error})"));
                }
                cx.notify();
            }
            Ok(()) => {
                self.pending_delete = None;
                // Every tab under the deleted path closes, including
                // loading ones (their read result would resurrect the
                // path). The confirmation modal already warned when a
                // closing tab had unsaved changes.
                let ids: Vec<u64> = self
                    .groups
                    .iter()
                    .flat_map(|group| group.tabs.iter())
                    .filter(|tab| {
                        tab.path
                            .as_deref()
                            .map(|p| p.starts_with(&path))
                            .unwrap_or(false)
                    })
                    .map(|tab| tab.id)
                    .collect();
                for id in ids {
                    self.remove_tab_by_id(id);
                }
                if self
                    .selected_path
                    .as_deref()
                    .map(|p| p.starts_with(path.as_path()))
                    .unwrap_or(false)
                {
                    self.selected_path = path.parent().map(|p| p.to_path_buf());
                }
                self.load_tree_level(path.parent().map(|p| p.to_path_buf()), cx);
                self.refresh_git_status(cx);
                let deleted_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("item");
                self.set_status_message(
                    format!("Moved {deleted_name} to the Recycle Bin"),
                    false,
                    cx,
                );
                self.title_cache = None;
                self.refocus_editor = true;
                cx.notify();
            }
        }
    }

    /// Show a transient status-bar message: notices expire after 3 s,
    /// errors after 6 s. The expiry is one finite timer task per message
    /// (allowed idle work, see DECISIONS 0005); `seq` stops an older timer
    /// from clearing a newer message.
    fn set_status_message(
        &mut self,
        text: impl Into<String>,
        is_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.status_seq += 1;
        let seq = self.status_seq;
        self.status_message = Some(StatusMessage {
            text: text.into(),
            seq,
            is_error,
        });
        let secs = if is_error { 6 } else { 3 };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(secs))
                .await;
            this.update(cx, |view, cx| {
                if view.status_message.as_ref().map(|m| m.seq) == Some(seq) {
                    view.status_message = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Start or stop the live server (status bar play/stop button and the
    /// `Live: <port>` segment both land here).
    fn toggle_live_server(&mut self, cx: &mut Context<Self>) {
        if let Some(server) = self.live_server.take() {
            server.stop();
            self.set_status_message("Live server stopped", false, cx);
            return;
        }
        let root = self.project_root.clone().or_else(|| {
            self.document()
                .and_then(|document| document.path_clone())
                .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
        });
        let Some(root) = root else {
            self.set_status_message("Open a folder to start the live server", true, cx);
            return;
        };
        match crate::live_server::LiveServer::start(&root) {
            Ok(server) => {
                let port = server.port;
                self.live_server = Some(server);
                self.set_status_message(
                    format!("Live server running on http://127.0.0.1:{port}"),
                    false,
                    cx,
                );
                cx.open_url(&format!("http://127.0.0.1:{port}/"));
            }
            Err(message) => self.set_status_message(message, true, cx),
        }
    }

    /// Toggle the active buffer's line ending; marks the tab modified.
    /// Stored text is untouched — the next save normalizes to the new style.
    fn toggle_line_ending(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let next = match document.buffer().line_ending() {
            fasditor_core::LineEnding::Lf => fasditor_core::LineEnding::CrLf,
            fasditor_core::LineEnding::CrLf => fasditor_core::LineEnding::Lf,
        };
        document.buffer_mut().set_line_ending(next);
        document.history_mut().mark_modified();
        cx.notify();
    }

    fn collapse_all_folders(&mut self, cx: &mut Context<Self>) {
        collapse_all(&mut self.tree_roots);
        self.tree_scroll_line = 0;
        self.pending_expand.clear();
        self.save_session_now();
        cx.notify();
    }

    fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                this.update(cx, |view, cx| {
                    for path in paths {
                        view.open_path(path, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |view, cx| view.open_folder(path, cx)).ok();
            }
        })
        .detach();
    }

    /// Folder new files/folders are created in: the selected folder, the
    /// parent of the selected file, or the project root.
    fn target_folder(&self) -> PathBuf {
        if let Some(selected) = &self.selected_path {
            if selected.is_dir() {
                return selected.clone();
            }
            if let Some(parent) = selected.parent() {
                return parent.to_path_buf();
            }
        }
        self.project_root.clone().unwrap_or_default()
    }

    fn show_prompt(&mut self, state: PromptState, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.prompt = Some(state);
        self.prompt_active_input = true;
        self.drag_anchor = None;
        self.ensure_prompt_visible(window);
        window.focus(&self.prompt_handle, cx);
        cx.notify();
    }

    fn prompt_is_active(&self) -> bool {
        self.prompt.is_some() && self.prompt_active_input
    }

    /// Keep every prompt field's caret inside its visible slice.
    /// Character budgets for the (Input, Find, Replace) prompt fields:
    /// the window width minus each row's measured chrome (labels, match
    /// count, buttons, gaps, bar/field padding), at a measured per-char
    /// advance with a small safety factor. The budgets must match the
    /// real field widths — too small and the slice never fills the field
    /// (text slides with empty space at the right), too large and the
    /// caret is clipped off the end. The advance safety factor keeps
    /// the slice just inside the field; the caret rides at its right
    /// edge, like a normal single-line input.
    fn prompt_avails(&self, window: &Window) -> (usize, usize, usize) {
        let vw = f32::from(window.viewport_size().width);
        let advance = (ui_text_width(window, "x", 13.0) * 1.08).max(1.0);
        let budget = |chrome: f32| -> usize { (((vw - chrome) / advance) as usize).clamp(8, 400) };
        let Some(prompt) = &self.prompt else {
            return (budget(220.0), budget(514.0), budget(514.0));
        };
        // Bar padding 2×12 + field border/padding 18 belong to every row.
        let input_chrome = 24.0
            + ui_text_width(window, input_caption(prompt.action.as_ref()), 13.0)
            + 18.0
            + 16.0
            + 28.0;
        // Find row fixed chrome (the Replace row needs less, so this
        // budget governs both fields and they stay equal): bar
        // padding 24 + toggles 3×28 + row gaps 8×8 + count + label
        // slot 68 + Prev/Next 2×84 + close 28 + field border/padding
        // 18. Both fields stretch to fill what is left.
        let count_w = match &prompt.search_error {
            Some(error) => ui_text_width(window, error, 12.0),
            None => ui_text_width(
                window,
                &format!(
                    "{} of {}",
                    prompt.current_match.map(|c| c + 1).unwrap_or(0),
                    prompt.matches.len()
                ),
                12.0,
            ),
        };
        let find_chrome = 24.0 + 84.0 + 64.0 + count_w + 68.0 + 84.0 + 84.0 + 28.0 + 18.0;
        (
            budget(input_chrome),
            budget(find_chrome),
            budget(find_chrome),
        )
    }

    fn ensure_prompt_visible(&mut self, window: &Window) {
        let (input_avail, find_avail, replace_avail) = self.prompt_avails(window);
        if let Some(prompt) = &mut self.prompt {
            match prompt.kind {
                PromptKind::Input => prompt.input.ensure_visible(input_avail),
                PromptKind::Find | PromptKind::Replace => {
                    prompt.find.ensure_visible(find_avail);
                    prompt.replace.ensure_visible(replace_avail);
                }
            }
        }
    }

    fn open_input(
        &mut self,
        action: PromptAction,
        field: FieldState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let memory = self.find_memory.clone();
        self.show_prompt(
            PromptState {
                kind: PromptKind::Input,
                action: Some(action),
                input: field,
                find: memory.find,
                replace: memory.replace,
                active: PromptFieldKind::Input,
                error: None,
                match_case: memory.match_case,
                regex: memory.regex,
                whole_word: memory.whole_word,
                matches: Arc::new(Vec::new()),
                current_match: None,
                search_error: None,
                snapshot: None,
                refresh_gen: 0,
            },
            window,
            cx,
        );
        self.refresh_input_error(cx);
    }

    fn open_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.target_folder();
        self.open_input(
            PromptAction::NewFile(dir),
            FieldState::default(),
            window,
            cx,
        );
    }

    fn open_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.target_folder();
        self.open_input(
            PromptAction::NewFolder(dir),
            FieldState::default(),
            window,
            cx,
        );
    }

    fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected_path.clone() else {
            return;
        };
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        // Select only the stem (before the last dot) for files; the whole
        // name for folders. A leading dot (".gitignore") is not an extension.
        let stem_end = if path.is_dir() {
            name.chars().count()
        } else {
            name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len())
        };
        let stem_chars = name[..stem_end].chars().count();
        self.open_input(
            PromptAction::Rename(path),
            FieldState {
                text: name,
                caret: stem_chars,
                anchor: 0,
                view_start: 0,
            },
            window,
            cx,
        );
    }

    fn open_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self
            .document()
            .map(|document| document.buffer().line_of(document.selection.head()) + 1)
            .unwrap_or(1);
        self.open_input(
            PromptAction::GoToLine,
            FieldState::new(line.to_string()),
            window,
            cx,
        );
    }

    fn open_find(&mut self, replace_mode: bool, window: &mut Window, cx: &mut Context<Self>) {
        let memory = self.find_memory.clone();
        let state = PromptState {
            kind: if replace_mode {
                PromptKind::Replace
            } else {
                PromptKind::Find
            },
            action: None,
            input: FieldState::default(),
            find: memory.find,
            replace: memory.replace,
            active: PromptFieldKind::Search,
            error: None,
            match_case: memory.match_case,
            regex: memory.regex,
            whole_word: memory.whole_word,
            matches: Arc::new(Vec::new()),
            current_match: None,
            search_error: None,
            snapshot: None,
            refresh_gen: 0,
        };
        // The find field opens with the last query only — never seeded
        // from the selection (owner ruling, 2026-12-14: a multi-line
        // selection flooded the field).
        self.show_prompt(state, window, cx);
    }

    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown_error = self.prompt.as_ref().and_then(|p| p.error.clone());
        if let Some(state) = self.prompt.take()
            && state.kind != PromptKind::Input
        {
            self.find_memory = FindMemory {
                find: state.find,
                replace: state.replace,
                match_case: state.match_case,
                regex: state.regex,
                whole_word: state.whole_word,
            };
        }
        self.drag_anchor = None;
        self.prompt_active_input = false;
        // A validation error shown in the status bar must not
        // outlive the prompt that caused it.
        if let Some(error) = shown_error
            && self
                .status_message
                .as_ref()
                .is_some_and(|m| m.text == error)
        {
            self.status_message = None;
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn refresh_input_error(&mut self, cx: &mut Context<Self>) {
        let (old_error, new_error) = {
            let Some(prompt) = &mut self.prompt else {
                return;
            };
            if prompt.kind != PromptKind::Input {
                return;
            }
            let Some(action) = prompt.action.clone() else {
                return;
            };
            let text = prompt.input.text.clone();
            let new_error = match &action {
                PromptAction::NewFile(dir) | PromptAction::NewFolder(dir) => {
                    input_error_for_new(dir, &text)
                }
                PromptAction::Rename(old) => {
                    let old_name = old
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default();
                    if text == old_name {
                        None
                    } else {
                        let parent = old.parent().unwrap_or_else(|| Path::new(""));
                        input_error_for_new(parent, &text)
                    }
                }
                PromptAction::GoToLine => {
                    if parse_line_col(&text).is_none() {
                        Some("Enter a line number, optionally line:column.".to_string())
                    } else {
                        None
                    }
                }
            };
            let old_error = std::mem::replace(&mut prompt.error, new_error.clone());
            (old_error, new_error)
        };
        // Validation messages live in the status bar (owner rule):
        // show on change, clear as soon as the input becomes valid.
        // `prompt.error` itself stays as the Enter gate.
        match (&old_error, &new_error) {
            (_, Some(message)) if new_error != old_error => {
                self.set_status_message(message.clone(), true, cx)
            }
            (Some(old), None) if self.status_message.as_ref().is_some_and(|m| &m.text == old) => {
                self.status_message = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn set_prompt_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(prompt) = &mut self.prompt {
            prompt.error = Some(message.clone());
        }
        self.set_status_message(message, true, cx);
    }

    fn confirm_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (action, name) = match &self.prompt {
            Some(prompt) if prompt.kind == PromptKind::Input && prompt.error.is_none() => {
                match &prompt.action {
                    Some(action) => (action.clone(), prompt.input.text.clone()),
                    None => return,
                }
            }
            _ => return,
        };
        match action {
            PromptAction::NewFile(dir) => match create_new_file(&dir, &name) {
                Ok(path) => {
                    self.close_prompt(window, cx);
                    if let Some(node) = find_node_mut(&mut self.tree_roots, &dir) {
                        node.expanded = true;
                    }
                    self.selected_path = Some(path.clone());
                    self.load_tree_level(Some(dir), cx);
                    self.open_path(path, cx);
                    self.refresh_git_status(cx);
                    self.set_status_message(format!("Created {name}"), false, cx);
                }
                Err(error) => self.set_prompt_error(prompt_error_of(&error), cx),
            },
            PromptAction::NewFolder(dir) => match create_folder(&dir, &name) {
                Ok(path) => {
                    self.close_prompt(window, cx);
                    if let Some(node) = find_node_mut(&mut self.tree_roots, &dir) {
                        node.expanded = true;
                    }
                    self.selected_path = Some(path);
                    self.load_tree_level(Some(dir), cx);
                    self.refresh_git_status(cx);
                    self.set_status_message(format!("Created folder {name}"), false, cx);
                }
                Err(error) => self.set_prompt_error(prompt_error_of(&error), cx),
            },
            PromptAction::Rename(old) => {
                let old_name = old
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_string();
                if name == old_name {
                    self.close_prompt(window, cx);
                    return;
                }
                match rename_path(&old, &name) {
                    Ok(new_path) => {
                        self.apply_rename(&old, &new_path);
                        let parent = old.parent().map(|p| p.to_path_buf());
                        self.close_prompt(window, cx);
                        self.load_tree_level(parent, cx);
                        self.refresh_git_status(cx);
                        self.set_status_message(format!("Renamed to {name}"), false, cx);
                    }
                    Err(error) => self.set_prompt_error(prompt_error_of(&error), cx),
                }
            }
            PromptAction::GoToLine => {
                let (line, col) = parse_line_col(&name).unwrap_or((1, 1));
                self.goto_line_col(line, col, cx);
                self.close_prompt(window, cx);
            }
        }
    }

    /// Point every tab (and the tree selection) at the renamed path.
    fn apply_rename(&mut self, old: &Path, new_path: &Path) {
        let remap = |path: &Path| -> Option<PathBuf> {
            path.strip_prefix(old).ok().map(|rest| new_path.join(rest))
        };
        for tab in self
            .groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
        {
            if let Some(path) = &tab.path
                && let Some(new_tab_path) = remap(path)
            {
                tab.path = Some(new_tab_path);
            }
            if let TabState::Ready(document) = &mut tab.state
                && let Some(path) = document.path_clone()
                && let Some(new_doc_path) = remap(&path)
            {
                let is_file = new_doc_path.is_file();
                let title = new_doc_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                let language = is_file.then(|| {
                    Language::from_extension(
                        new_doc_path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .unwrap_or(""),
                    )
                });
                {
                    let mut shared = document.shared_mut();
                    shared.path = Some(new_doc_path);
                    shared.title = title;
                    if let Some(language) = language {
                        shared.language = language;
                    }
                }
                if is_file {
                    document.invalidate_syntax();
                }
            }
        }
        if let Some(selected) = &self.selected_path
            && let Some(new_selected) = remap(selected)
        {
            self.selected_path = Some(new_selected);
        }
        self.title_cache = None;
    }

    fn goto_line_col(&mut self, line_1based: usize, col_1based: usize, cx: &mut Context<Self>) {
        if let Some(document) = self.document_mut() {
            let last = document.buffer().line_count().saturating_sub(1);
            let line = (line_1based - 1).min(last);
            let bounds = document.buffer().line_content_bounds(line);
            let col = (col_1based - 1).min(bounds.end - bounds.start);
            document.history_mut().break_coalescing();
            document.selection = Selection::caret(bounds.start + col);
            document.marked_utf16 = None;
        }
        self.scroll_caret_into_view();
        cx.notify();
    }

    /// Apply one document replacement as a single undoable edit.
    fn apply_doc_replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        after: Selection,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let change = edit::replace(&mut document.buffer_mut(), range, text);
        let info = edit_info(&document.buffer(), &change);
        document
            .history_mut()
            .record(change, EditKind::Other, before, after);
        document.selection = after;
        document.marked_utf16 = None;
        self.note_edit(&info);
        cx.notify();
    }

    /// Debounced match recompute after typing in the find field. A full
    /// scan clones the whole buffer, so doing it on every keystroke (held
    /// keys repeat ~30/s) made typing feel stuck on large files; one
    /// short finite timer (DECISIONS 0005 pattern) coalesces a burst —
    /// only the timer holding the latest generation recomputes.
    fn schedule_find_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        if prompt.kind == PromptKind::Input {
            return;
        }
        prompt.refresh_gen += 1;
        let generation = prompt.refresh_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            this.update(cx, |view, cx| {
                if view.prompt.as_ref().map(|p| p.refresh_gen) == Some(generation) {
                    view.refresh_matches();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Render-time recompute: only when the document moved under an
    /// unchanged query. Query edits wait for the debounce timer above.
    fn refresh_matches_for_render(&mut self) {
        let query_changed = match &self.prompt {
            Some(prompt) if prompt.kind != PromptKind::Input => {
                prompt.snapshot.as_ref().is_some_and(|s| {
                    s.2 != prompt.find.text
                        || s.3 != prompt.match_case
                        || s.4 != prompt.regex
                        || s.5 != prompt.whole_word
                })
            }
            _ => false,
        };
        if !query_changed {
            self.refresh_matches();
        }
    }

    /// Recompute find matches when tab/revision/query/toggles moved on.
    /// A failed search (unsupported regex) keeps the previous matches.
    fn refresh_matches(&mut self) {
        let Some(prompt) = &self.prompt else {
            return;
        };
        if prompt.kind == PromptKind::Input {
            return;
        }
        let (tab_id, revision, text, head) = match (self.active_tab_id(), self.document()) {
            (Some(tab_id), Some(document)) => (
                tab_id,
                document.history().revision(),
                document.buffer().to_string(),
                document.selection.head(),
            ),
            _ => (0, 0, String::new(), 0),
        };
        let key = (
            tab_id,
            revision,
            prompt.find.text.clone(),
            prompt.match_case,
            prompt.regex,
            prompt.whole_word,
        );
        if self.prompt.as_ref().and_then(|p| p.snapshot.as_ref()) == Some(&key) {
            return;
        }
        let options = SearchOptions {
            match_case: key.3,
            regex: key.4,
            whole_word: key.5,
        };
        let result = fasditor_core::find_matches(&text, &key.2, options);
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        match result {
            Ok(found) => {
                prompt.current_match = found
                    .iter()
                    .position(|m| m.end > head)
                    .or(if found.is_empty() { None } else { Some(0) });
                prompt.matches = Arc::new(found);
                prompt.search_error = None;
            }
            Err(error) => {
                prompt.search_error = Some(error.to_string());
            }
        }
        prompt.snapshot = Some(key);
    }

    /// Matches valid for the active tab right now, for the paint pass.
    pub fn search_matches_for_paint(&self) -> (Arc<Vec<Range<usize>>>, Option<usize>) {
        match &self.prompt {
            Some(prompt) if prompt.kind != PromptKind::Input => {
                (prompt.matches.clone(), prompt.current_match)
            }
            _ => (Arc::new(Vec::new()), None),
        }
    }

    fn select_match(&mut self, index: usize, cx: &mut Context<Self>) {
        let range = match &self.prompt {
            Some(prompt) => prompt.matches.get(index).cloned(),
            None => None,
        };
        let Some(range) = range else {
            return;
        };
        if let Some(prompt) = &mut self.prompt {
            prompt.current_match = Some(index);
        }
        if let Some(document) = self.document_mut() {
            document.history_mut().break_coalescing();
            document.selection = Selection::new(range.start, range.end);
            document.marked_utf16 = None;
        }
        self.scroll_caret_into_view();
        cx.notify();
    }

    fn find_nav(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.refresh_matches();
        let (len, current, head) = match (&self.prompt, self.document()) {
            (Some(prompt), document) => (
                prompt.matches.len(),
                prompt.current_match,
                document.map(|d| d.selection.head()).unwrap_or(0),
            ),
            _ => return,
        };
        if len == 0 {
            return;
        }
        let index = match current {
            Some(c) if forward => (c + 1) % len,
            Some(c) => (c + len - 1) % len,
            None => {
                let matches = &self.prompt.as_ref().expect("prompt checked").matches;
                if forward {
                    matches.iter().position(|m| m.end > head).unwrap_or(0)
                } else {
                    matches
                        .iter()
                        .rposition(|m| m.start < head)
                        .unwrap_or(len - 1)
                }
            }
        };
        self.select_match(index, cx);
    }

    fn replace_current(&mut self, cx: &mut Context<Self>) {
        self.refresh_matches();
        let (range, replacement) = match &self.prompt {
            Some(prompt) => match prompt.current_match.and_then(|i| prompt.matches.get(i)) {
                Some(range) => (range.clone(), prompt.replace.text.clone()),
                None => return,
            },
            None => return,
        };
        let replaced_end = range.start + replacement.chars().count();
        self.apply_doc_replace(range, &replacement, Selection::caret(replaced_end), cx);
        self.refresh_matches();
        // Advance to the first match at/after the inserted text (wrapping).
        let next = self.prompt.as_ref().and_then(|prompt| {
            prompt
                .matches
                .iter()
                .position(|m| m.start >= replaced_end)
                .or(if prompt.matches.is_empty() {
                    None
                } else {
                    Some(0)
                })
        });
        if let Some(index) = next {
            self.select_match(index, cx);
        }
    }

    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        self.refresh_matches();
        let (matches, replacement) = match &self.prompt {
            Some(prompt) if !prompt.matches.is_empty() => {
                (prompt.matches.clone(), prompt.replace.text.clone())
            }
            _ => return,
        };
        let Some(document) = self.document() else {
            return;
        };
        let text = document.buffer().to_string();
        let total = document.buffer().len_chars();
        let head = document.selection.head();
        let new_text = fasditor_core::apply_replacements(&text, &matches, &replacement);
        let caret = head.min(new_text.chars().count());
        self.apply_doc_replace(0..total, &new_text, Selection::caret(caret), cx);
        self.refresh_matches();
    }

    fn prompt_enter(&mut self, shift: bool, cx: &mut Context<Self>) {
        match self.prompt.as_ref().map(|p| (p.kind, p.active)) {
            Some((PromptKind::Replace, PromptFieldKind::Replace)) => {
                self.replace_current(cx);
            }
            Some((_, PromptFieldKind::Search)) => {
                self.find_nav(!shift, cx);
            }
            _ => {}
        }
    }

    /// The active field's selected text, or `None` for an empty selection.
    fn active_field_selection_text(&self) -> Option<String> {
        let prompt = self.prompt.as_ref()?;
        let field = prompt.field();
        let range = field.sel_range();
        if range.start == range.end {
            return None;
        }
        Some(field.chars()[range].iter().collect())
    }

    fn with_active_field(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut FieldState)) {
        if let Some(prompt) = &mut self.prompt {
            edit(prompt.field_mut());
        }
        if matches!(
            self.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::Input)
        ) {
            self.refresh_input_error(cx);
        }
    }

    fn prompt_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(kind) = self.prompt.as_ref().map(|p| p.kind) else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let control = event.keystroke.modifiers.control;
        let shift = event.keystroke.modifiers.shift;
        let alt = event.keystroke.modifiers.alt;

        if alt && kind != PromptKind::Input {
            let toggle = match key {
                "c" => Some(0),
                "r" => Some(1),
                "w" => Some(2),
                _ => None,
            };
            if let Some(which) = toggle
                && let Some(prompt) = &mut self.prompt
            {
                match which {
                    0 => prompt.match_case = !prompt.match_case,
                    1 => prompt.regex = !prompt.regex,
                    _ => prompt.whole_word = !prompt.whole_word,
                }
                self.schedule_find_refresh(cx);
                cx.notify();
                return true;
            }
            return false;
        }

        // Printable characters insert directly from the keydown. Relying on
        // the platform character/IME path alone left prefilled fields (where
        // an IME selection exists) ignoring typed letters. When the platform
        // prefers character input (IME composition), that path still handles
        // the text, and returning true stops propagation so no second
        // character arrives through it.
        if !control
            && !alt
            && !event.keystroke.modifiers.platform
            && !event.prefer_character_input
            && let Some(chars) = event.keystroke.key_char.clone()
        {
            self.with_active_field(cx, |field| field.replace_selection(&chars));
            if kind == PromptKind::Input {
                self.refresh_input_error(cx);
            }
            self.schedule_find_refresh(cx);
            cx.notify();
            return true;
        }

        match (key, control) {
            ("escape", _) => {
                self.close_prompt(window, cx);
                true
            }
            ("enter", _) => {
                match kind {
                    PromptKind::Input => self.confirm_input(window, cx),
                    _ => self.prompt_enter(shift, cx),
                }
                true
            }
            ("tab", false) => {
                if kind == PromptKind::Replace
                    && let Some(prompt) = &mut self.prompt
                {
                    prompt.active = match prompt.active {
                        PromptFieldKind::Search => PromptFieldKind::Replace,
                        _ => PromptFieldKind::Search,
                    };
                    cx.notify();
                }
                true
            }
            ("f3", _) => {
                self.find_nav(!shift, cx);
                true
            }
            ("backspace", false) => {
                self.with_active_field(cx, |f| f.backspace());
                self.schedule_find_refresh(cx);
                cx.notify();
                true
            }
            ("backspace", true) => {
                self.with_active_field(cx, |f| {
                    f.anchor = word_left_index(&f.chars(), f.caret);
                    f.backspace();
                });
                self.schedule_find_refresh(cx);
                cx.notify();
                true
            }
            ("delete", false) => {
                self.with_active_field(cx, |f| f.delete_forward());
                self.schedule_find_refresh(cx);
                cx.notify();
                true
            }
            ("delete", true) => {
                self.with_active_field(cx, |f| {
                    f.anchor = word_right_index(&f.chars(), f.caret);
                    f.delete_forward();
                });
                self.schedule_find_refresh(cx);
                cx.notify();
                true
            }
            ("left", c) => {
                self.with_active_field(cx, |f| f.move_left(c, shift));
                cx.notify();
                true
            }
            ("right", c) => {
                self.with_active_field(cx, |f| f.move_right(c, shift));
                cx.notify();
                true
            }
            ("home", _) => {
                self.with_active_field(cx, |f| f.move_home(shift));
                cx.notify();
                true
            }
            ("end", _) => {
                self.with_active_field(cx, |f| f.move_end(shift));
                cx.notify();
                true
            }
            // Single-line fields: swallow Up/Down so the document caret
            // behind the prompt does not move.
            ("up", _) | ("down", _) => true,
            ("a", true) => {
                self.with_active_field(cx, |f| f.select_all());
                cx.notify();
                true
            }
            // Clipboard acts on the prompt field itself (never the
            // document behind it). An empty selection copies nothing,
            // matching the document behaviour.
            ("c", true) => {
                if let Some(text) = self.active_field_selection_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                true
            }
            ("x", true) => {
                if let Some(text) = self.active_field_selection_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.with_active_field(cx, |f| f.replace_selection(""));
                    self.schedule_find_refresh(cx);
                    cx.notify();
                }
                true
            }
            ("v", true) => {
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                {
                    // Fields are single-line; pasted line breaks go away.
                    let single_line: String =
                        text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                    self.with_active_field(cx, |f| f.replace_selection(&single_line));
                    self.schedule_find_refresh(cx);
                    cx.notify();
                }
                true
            }
            // Field undo history is not kept; swallow instead of falling
            // through to document undo shortcuts.
            ("z", true) | ("y", true) => true,
            _ => false,
        }
    }

    /// Typed/IME text arriving while the prompt is open edits the active
    /// field instead of the document.
    fn prompt_ime_replace(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(prompt) = &mut self.prompt {
            let field = prompt.field_mut();
            if let Some(range) = range_utf16 {
                let lo = str_utf16_to_char(&field.text, range.start);
                let hi = str_utf16_to_char(&field.text, range.end).max(lo);
                field.anchor = lo;
                field.caret = hi;
            }
            field.replace_selection(text);
        }
        if matches!(
            self.prompt.as_ref().map(|p| p.kind),
            Some(PromptKind::Input)
        ) {
            self.refresh_input_error(cx);
        }
        self.schedule_find_refresh(cx);
        cx.notify();
    }

    /// Advance width of one character in the loaded editor font.
    pub fn advance(&self) -> f32 {
        self.font.advance
    }

    /// Whole-pixel line height at the current zoom level.
    pub fn line_height(&self) -> f32 {
        line_height_for(self.font_size)
    }

    /// Whether word wrap is on (the persisted setting).
    pub fn word_wrap(&self) -> bool {
        self.settings.word_wrap
    }

    /// Characters per visual row when wrapped: the text-area width in px
    /// (viewport minus gutter and padding on both sides) over the advance.
    pub fn wrap_max_chars(&self, line_count: usize) -> usize {
        self.wrap_max_chars_at(self.active_group, line_count, self.viewport.0)
    }

    /// Wrap width for one group at an explicit pixel width (the paint pass
    /// wraps each column at its own width).
    pub fn wrap_max_chars_at(&self, group_index: usize, line_count: usize, width_px: f32) -> usize {
        let advance = self.advance();
        if advance <= 0.0 {
            return 1;
        }
        let text_width =
            width_px - self.gutter_width_for(group_index, line_count) - TEXT_PADDING * 2.0;
        ((text_width / advance).floor() as usize).max(1)
    }

    /// Byte ranges of one logical line's visual segments (a single whole-line
    /// range when wrap is off).
    fn line_segments(&self, document: &Document, line: usize) -> Vec<Range<usize>> {
        segments_of(
            document,
            line,
            self.settings.word_wrap,
            self.wrap_max_chars(document.buffer().line_count()),
        )
    }

    /// The scroll position clamped into the buffer: (line, segment), with
    /// the line snapped forward out of any folded block.
    fn clamped_scroll(&self, document: &Document) -> (usize, usize) {
        let last = document.buffer().line_count().saturating_sub(1);
        let snapped = document.visible_line_forward(document.scroll_line.min(last));
        let forward = snapped == document.scroll_line.min(last);
        let seg = if forward {
            document.scroll_seg.min(
                self.line_segments(document, snapped)
                    .len()
                    .saturating_sub(1),
            )
        } else {
            0
        };
        (snapped, seg)
    }

    /// Move a (line, segment) position by `delta` visual rows, clamped to
    /// the document ends.
    fn step_visual(
        &self,
        document: &Document,
        line: usize,
        seg: usize,
        delta: isize,
    ) -> (usize, usize) {
        let last = document.buffer().line_count().saturating_sub(1);
        let (mut line, mut seg) = (line.min(last), seg);
        // Stepping treats folded lines as nonexistent: crossing between
        // visible lines jumps over hidden blocks in the same step.
        let mut remaining = delta;
        while remaining > 0 {
            if seg + 1 < self.line_segments(document, line).len() {
                seg += 1;
            } else if line < last {
                line = document.visible_line_forward(line + 1);
                seg = 0;
            } else {
                break;
            }
            remaining -= 1;
        }
        while remaining < 0 {
            if seg > 0 {
                seg -= 1;
            } else if line > 0 {
                line = document.visible_line_backward(line - 1);
                seg = self.line_segments(document, line).len().saturating_sub(1);
            } else {
                break;
            }
            remaining += 1;
        }
        (line, seg)
    }

    /// Visual rows from `from` to `to` (negative when `to` is above `from`).
    /// Walks only the lines between them, which is a screenful in practice.
    fn visual_rows_between(
        &self,
        document: &Document,
        from: (usize, usize),
        to: (usize, usize),
    ) -> isize {
        if to < from {
            return -self.visual_rows_between(document, to, from);
        }
        if to.0 == from.0 {
            return to.1 as isize - from.1 as isize;
        }
        let mut rows = (self.line_segments(document, from.0).len() - from.1) as isize;
        for line in from.0 + 1..to.0 {
            if !document.is_hidden_line(line) {
                rows += self.line_segments(document, line).len() as isize;
            }
        }
        rows + to.1 as isize
    }

    /// Scroll by `delta` visual rows (word-wrap scrolling). Associated fn
    /// (no `&self`) so callers can hold `&mut Document` while calling it;
    /// `max_chars` is precomputed by the caller.
    fn scroll_visual_by(document: &mut Document, max_chars: usize, delta: isize) {
        let last = document.buffer().line_count().saturating_sub(1);
        let mut line = document.visible_line_forward(document.scroll_line.min(last));
        let seg_reset = line != document.scroll_line.min(last);
        let mut seg = if seg_reset {
            0
        } else {
            document.scroll_seg.min(
                segments_of(document, line, true, max_chars)
                    .len()
                    .saturating_sub(1),
            )
        };
        let mut remaining = delta;
        while remaining > 0 {
            if seg + 1 < segments_of(document, line, true, max_chars).len() {
                seg += 1;
            } else if line < last {
                line = document.visible_line_forward(line + 1);
                seg = 0;
            } else {
                break;
            }
            remaining -= 1;
        }
        while remaining < 0 {
            if seg > 0 {
                seg -= 1;
            } else if line > 0 {
                line = document.visible_line_backward(line - 1);
                seg = segments_of(document, line, true, max_chars)
                    .len()
                    .saturating_sub(1);
            } else {
                break;
            }
            remaining += 1;
        }
        // Stop with the last visible visual row at the top.
        let max_start = document.max_scroll_start(true, max_chars);
        if (line, seg) > max_start {
            line = max_start.0;
            seg = max_start.1;
        }
        document.scroll_line = line;
        document.scroll_seg = seg;
    }

    /// The caret's visual position: (line, segment index, segment byte range
    /// within the line text, caret column in chars within the segment). A
    /// caret exactly at a segment end belongs to the next segment.
    fn caret_visual(&self, document: &Document) -> (usize, usize, Range<usize>, usize) {
        let head = document.selection.head();
        let line = document.buffer().line_of(head);
        let content = document.buffer().line_content_bounds(line);
        let text = document.buffer().slice(content.clone());
        let head_byte =
            document.buffer().byte_of_char(head) - document.buffer().byte_of_char(content.start);
        let segments = self.line_segments(document, line);
        let seg_index = segments
            .iter()
            .position(|range| head_byte < range.end)
            .unwrap_or_else(|| segments.len().saturating_sub(1));
        let range = segments[seg_index].clone();
        let visual_col = text[range.start..head_byte.min(range.end)].chars().count();
        (line, seg_index, range, visual_col)
    }

    /// Char index at a visual column inside a target segment.
    fn char_at_visual_col(
        &self,
        document: &Document,
        line: usize,
        seg_range: &Range<usize>,
        visual_col: usize,
    ) -> usize {
        let content = document.buffer().line_content_bounds(line);
        let text = document.buffer().slice(content.clone());
        let seg_start_char = text[..seg_range.start].chars().count();
        let seg_char_len = text[seg_range.clone()].chars().count();
        content.start + seg_start_char + visual_col.min(seg_char_len)
    }

    /// Up/down/page movement by visual rows (word wrap on).
    fn visual_move_selection(
        &self,
        document: &Document,
        selection: Selection,
        delta: isize,
        extend: bool,
    ) -> Selection {
        let (line, seg, _range, visual_col) = self.caret_visual(document);
        // Preserve the goal column across short segments/lines, like core's
        // logical-line movement: once clamped by a short row, the caret must
        // return to its original column on the next long row.
        let goal = selection.goal_column().unwrap_or(visual_col);
        let (target_line, target_seg) = self.step_visual(document, line, seg, delta);
        let segments = self.line_segments(document, target_line);
        let range = &segments[target_seg.min(segments.len().saturating_sub(1))];
        let target = self.char_at_visual_col(document, target_line, range, goal);
        Selection::raw(
            if extend { selection.anchor() } else { target },
            target,
            Some(goal),
        )
    }

    /// Wrapped motion for the keys that move visually; `None` keeps the
    /// caller's logical-line handling. Home/End deliberately stay logical
    /// (smart home / line end) even when wrapped, matching unwrapped behavior.
    fn wrap_motion(
        &self,
        document: &Document,
        key: &str,
        control: bool,
        extend: bool,
        rows: usize,
    ) -> Option<Selection> {
        if !self.settings.word_wrap {
            return None;
        }
        let selection = document.selection;
        Some(match (key, control) {
            ("up", _) => self.visual_move_selection(document, selection, -1, extend),
            ("down", _) => self.visual_move_selection(document, selection, 1, extend),
            ("pageup", _) => self.visual_move_selection(
                document,
                selection,
                -(rows.saturating_sub(1) as isize),
                extend,
            ),
            ("pagedown", _) => self.visual_move_selection(
                document,
                selection,
                rows.saturating_sub(1) as isize,
                extend,
            ),
            _ => return None,
        })
    }

    /// Width of the line-number gutter for the current line count.
    pub fn gutter_width(&self, line_count: usize) -> f32 {
        self.gutter_width_for(self.active_group, line_count)
    }

    /// Gutter width for one group: that group's document folds decide the
    /// chevron slot, so numbers never collide with the arrow on hover.
    pub fn gutter_width_for(&self, group_index: usize, line_count: usize) -> f32 {
        let digits = line_count.to_string().len().max(2);
        let chevron_space = if self
            .groups
            .get(group_index)
            .and_then(|group| group.document())
            .is_some_and(|document| !document.folds.is_empty())
        {
            16.0
        } else {
            0.0
        };
        digits as f32 * self.advance() + TEXT_PADDING * 2.0 + chevron_space
    }

    /// The active group: every document-level command acts on its active tab.
    fn group(&self) -> &Group {
        &self.groups[self.active_group]
    }

    fn group_mut(&mut self) -> &mut Group {
        &mut self.groups[self.active_group]
    }

    /// Index of the active group (the paint pass registers text input only
    /// for that group's element).
    pub fn active_group(&self) -> usize {
        self.active_group
    }

    /// Focus a group and sync the shared viewport mirror to its last size.
    fn switch_group(&mut self, group: usize) {
        if group < self.groups.len() && group != self.active_group {
            self.active_group = group;
            self.viewport = self.groups[group].viewport;
            self.title_cache = None;
        }
    }

    /// Id of the active tab, if any.
    fn active_tab_id(&self) -> Option<u64> {
        self.group().active_tab().map(|tab| tab.id)
    }

    pub fn document(&self) -> Option<&Document> {
        self.group().document()
    }

    fn document_mut(&mut self) -> Option<&mut Document> {
        let group = self.group_mut();
        match group.tabs.get_mut(group.active).map(|tab| &mut tab.state) {
            Some(TabState::Ready(document)) => Some(document),
            _ => None,
        }
    }

    /// What a group's paint pass should draw. `Ready` carries the
    /// document by reference; each column paints its own document.
    pub fn state_for(&self, group: usize) -> EditorStateView<'_> {
        let Some(tab) = self.groups.get(group).and_then(|group| group.active_tab()) else {
            return EditorStateView::Hint;
        };
        match &tab.state {
            TabState::Loading => EditorStateView::Loading,
            TabState::Error { error, .. } => EditorStateView::Error { error },
            TabState::Ready(document) => {
                let state = EditorState {
                    scroll_line: document.scroll_line,
                    scroll_seg: document.scroll_seg,
                    scroll_x: document.scroll_x,
                };
                EditorStateView::Ready(state, document)
            }
        }
    }

    fn apply_read(
        &mut self,
        tab_id: u64,
        path: PathBuf,
        result: Result<LoadedText, LoadError>,
        cx: &mut Context<Self>,
    ) {
        let restore = self.tab_restore.remove(&tab_id);
        // Session restore can list the same file in several groups; share
        // the first ready model instead of loading an independent copy.
        let existing = if result.is_ok() {
            self.groups
                .iter()
                .flat_map(|group| group.tabs.iter())
                .find_map(|tab| {
                    if tab.id != tab_id
                        && tab.path.as_deref() == Some(path.as_path())
                        && let TabState::Ready(document) = &tab.state
                    {
                        Some(std::rc::Rc::clone(&document.shared))
                    } else {
                        None
                    }
                })
        } else {
            None
        };
        let Some(tab) = self
            .groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
            .find(|tab| tab.id == tab_id)
        else {
            return; // Tab closed while loading; drop the result.
        };
        tab.state = match result {
            Ok(loaded) => {
                let mut document = if let Some(shared) = existing {
                    Document::from_shared(shared)
                } else {
                    let indent = detect_indent(&loaded.text);
                    let language = Language::from_extension(
                        path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                    );
                    let title = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Untitled")
                        .to_string();
                    let mut shared = SharedFile::new(title);
                    shared.buffer = TextBuffer::from_string(loaded.text);
                    shared.path = Some(path);
                    shared.has_bom = loaded.has_bom;
                    shared.indent = indent;
                    shared.language = language;
                    Document::from_shared(std::rc::Rc::new(std::cell::RefCell::new(shared)))
                };
                if let Some((scroll_line, caret)) = restore {
                    document.scroll_line = scroll_line;
                    let len = document.buffer().len_chars();
                    let caret = caret.min(len);
                    document.selection = Selection::new(caret, caret);
                }
                TabState::Ready(Box::new(document))
            }
            Err(error) => TabState::Error { path, error },
        };
        self.clamp_tab_scroll(tab_id);
        cx.notify();
    }

    fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let inserted = edit::insert(&mut document.buffer_mut(), before, text);
        if let Some(change) = inserted {
            let kind = if text.chars().count() == 1 {
                EditKind::Typing
            } else {
                EditKind::Other
            };
            let after = Selection::caret(change.end());
            let edit_info = edit_info(&document.buffer(), &change);
            document.history_mut().record(change, kind, before, after);
            document.selection = after;
            document.marked_utf16 = None;
            self.note_edit(&edit_info);
        }
        cx.notify();
    }

    fn newline(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let caret = before.head();
        let line = document.buffer().line_of(caret);
        let bounds = document.buffer().line_content_bounds(line);
        let text = document.buffer().slice(bounds.clone());
        let indent_end = text
            .chars()
            .take_while(|c| matches!(*c, ' ' | '\t'))
            .count();
        let indent = &text[..indent_end];
        let ending = document.buffer().line_ending().as_str();
        let change = edit::replace(
            &mut document.buffer_mut(),
            before.range(),
            &format!("{}{}", ending, indent),
        );
        let after = Selection::caret(change.end());
        let edit_info = edit_info(&document.buffer(), &change);
        document
            .history_mut()
            .record(change, EditKind::Other, before, after);
        document.selection = after;
        document.marked_utf16 = None;
        self.note_edit(&edit_info);
        cx.notify();
    }

    /// Copy the selected text to the system clipboard. An empty selection copies
    /// nothing (there is no copy-line behaviour).
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        if document.selection.is_empty() {
            return;
        }
        let text = document.buffer().slice(document.selection.range());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Cut the selection: copy it, then delete it as one undoable edit. An empty
    /// selection cuts nothing (and must not fall through to a forward delete).
    fn cut_selection(&mut self, cx: &mut Context<Self>) {
        let has_selection = self
            .document()
            .map(|document| !document.selection.is_empty())
            .unwrap_or(false);
        if !has_selection {
            return;
        }
        self.copy_selection(cx);
        self.delete_unit(false, false, cx);
    }

    /// Paste the clipboard text at the selection, rewriting its line endings to
    /// the buffer's own so the buffer never gains mixed endings.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let Some(ending) = self
            .document()
            .map(|document| document.buffer().line_ending())
        else {
            return;
        };
        let text = normalize_line_endings(&text, ending);
        self.insert_text(&text, cx);
    }

    /// Tab (indent) or Shift+Tab (unindent) using the document's detected style.
    /// Unindenting a line with nothing to remove changes nothing.
    fn indent_selection(&mut self, unindent: bool, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let indent = document.indent();
        let result = if unindent {
            edit::unindent(&mut document.buffer_mut(), before, indent)
        } else {
            Some(edit::indent(&mut document.buffer_mut(), before, indent))
        };
        if let Some((change, after)) = result {
            let edit_info = edit_info(&document.buffer(), &change);
            document
                .history_mut()
                .record(change, EditKind::Other, before, after);
            document.selection = after;
            document.marked_utf16 = None;
            self.note_edit(&edit_info);
            cx.notify();
        }
    }

    fn delete_unit(&mut self, word: bool, forward: bool, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let indent = document.indent();
        let change = match (word, forward) {
            (false, false) => edit::backspace(&mut document.buffer_mut(), before, indent),
            (false, true) => edit::delete(&mut document.buffer_mut(), before),
            (true, false) => edit::delete_word_left(&mut document.buffer_mut(), before),
            (true, true) => edit::delete_word_right(&mut document.buffer_mut(), before),
        };
        if let Some(change) = change {
            let kind = match (word, forward) {
                (false, false) => EditKind::Backspace,
                (false, true) => EditKind::Delete,
                _ => EditKind::Other,
            };
            let after = Selection::caret(change.range.start);
            let edit_info = edit_info(&document.buffer(), &change);
            document.history_mut().record(change, kind, before, after);
            document.selection = after;
            self.note_edit(&edit_info);
        }
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let selection = {
            let mut shared = document.shared_mut();
            let SharedFile {
                history, buffer, ..
            } = &mut *shared;
            history.undo(buffer)
        };
        if let Some(selection) = selection {
            let len = document.buffer().len_chars();
            document.selection =
                Selection::new(selection.anchor().min(len), selection.head().min(len));
            document.marked_utf16 = None;
            cx.notify();
        }
        // Span adjustment only tracks forward edits; undo drops to plain
        // until the background reparse lands. Any parse still in flight was
        // started from the pre-undo text and must be discarded.
        document.invalidate_syntax();
        self.clamp_sister_views_after_change();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let selection = {
            let mut shared = document.shared_mut();
            let SharedFile {
                history, buffer, ..
            } = &mut *shared;
            history.redo(buffer)
        };
        if let Some(selection) = selection {
            let len = document.buffer().len_chars();
            document.selection =
                Selection::new(selection.anchor().min(len), selection.head().min(len));
            document.marked_utf16 = None;
            cx.notify();
        }
        document.invalidate_syntax();
        self.clamp_sister_views_after_change();
    }

    /// Save the active document to its file in the background, so the UI thread
    /// never blocks on disk. Untitled documents have nowhere to save yet
    /// (Save As is a later milestone), so they are left untouched.
    fn save_document(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id() else {
            return;
        };
        // Untitled tabs have nowhere to write yet: Ctrl+S opens Save As.
        if self
            .tab_document(tab_id)
            .and_then(|d| d.path_clone())
            .is_none()
        {
            self.save_as_tab(tab_id, cx);
            return;
        }
        self.start_save(tab_id, cx);
    }

    /// Start a background save for one tab. Returns false when there is
    /// nothing to save (already saving, or no path yet).
    fn start_save(&mut self, tab_id: u64, cx: &mut Context<Self>) -> bool {
        let Some(document) = self.tab_document(tab_id) else {
            return false;
        };
        let shared = std::rc::Rc::clone(&document.shared);
        let (in_flight, path, text, has_bom) = {
            let shared = document.shared();
            (
                shared.save_in_flight,
                shared.path.clone(),
                shared.buffer.to_string(),
                shared.has_bom,
            )
        };
        if in_flight {
            return false;
        }
        let Some(path) = path else {
            return false;
        };
        shared.borrow_mut().save_in_flight = true;
        cx.spawn(async move |this, cx| {
            let written = text.clone();
            let result = cx
                .background_spawn(async move { save_text_file(&path, &written, has_bom) })
                .await;
            this.update(cx, |view, cx| {
                view.apply_save_result(tab_id, shared, text, result, cx)
            })
            .ok();
        })
        .detach();
        true
    }

    /// Fold a finished background save back into the shared file. The saved
    /// marker only advances when the buffer still holds exactly what was
    /// written, so typing during the save keeps the file marked modified. A
    /// failed save leaves the modified flag set, logs the technical detail,
    /// and shows a short message in the modal or the status bar. When the save
    /// belonged to a pending close confirmation, success completes the close.
    fn apply_save_result(
        &mut self,
        tab_id: u64,
        shared: std::rc::Rc<std::cell::RefCell<SharedFile>>,
        saved_text: String,
        result: Result<(), FileError>,
        cx: &mut Context<Self>,
    ) {
        let path = shared.borrow().path.clone();
        let saved_in_project = path
            .as_deref()
            .zip(self.project_root.as_deref())
            .is_some_and(|(path, root)| path.starts_with(root));
        if result.is_ok() && saved_in_project {
            self.refresh_git_status(cx);
        }
        enum Outcome {
            Saved,
            ChangedDuringSave,
            Failed(FileError),
        }
        let outcome = {
            let mut shared = shared.borrow_mut();
            shared.save_in_flight = false;
            match result {
                Ok(()) if shared.buffer.to_string() == saved_text => {
                    shared.history.mark_saved();
                    Outcome::Saved
                }
                Ok(()) => Outcome::ChangedDuringSave,
                Err(error) => Outcome::Failed(error),
            }
        };
        match outcome {
            Outcome::Saved => {
                if let Some(server) = &self.live_server {
                    server.bump();
                }
                // A Save As may have created this file inside the project:
                // reload its folder level when the tree doesn't show it yet.
                if let Some(path) = path
                    && self
                        .project_root
                        .as_deref()
                        .is_some_and(|root| path.starts_with(root))
                    && find_node(&self.tree_roots, &path).is_none()
                    && let Some(parent) = path.parent().map(|parent| parent.to_path_buf())
                {
                    self.load_tree_level(Some(parent), cx);
                }
                let completes_close = self
                    .pending_close
                    .as_ref()
                    .map(|pending| pending.tab_id == tab_id)
                    .unwrap_or(false);
                if completes_close {
                    self.pending_close = None;
                    self.remove_tab_by_id(tab_id);
                    self.refocus_editor = true;
                    if self.close_window_pending {
                        self.resume_window_close = true;
                    }
                    if self.close_all_pending {
                        self.resume_close_all = true;
                    }
                } else if let Some(title) = self.tab_document(tab_id).map(|d| d.title_string()) {
                    self.set_status_message(format!("Saved {title}"), false, cx);
                }
            }
            Outcome::ChangedDuringSave => {}
            Outcome::Failed(error) => {
                eprintln!("Fasditor: could not save: {error}");
                let message = format!("Could not save the file. ({error})");
                if let Some(pending) = &mut self.pending_close
                    && pending.tab_id == tab_id
                {
                    pending.error = Some(message);
                } else {
                    self.set_status_message(message, true, cx);
                }
            }
        }
        cx.notify();
    }

    /// Revert File: reload the active tab from disk. A modified tab
    /// confirms first (the reload discards its unsaved changes); a
    /// clean tab reverts immediately. Untitled tabs have no file to
    /// revert to (the menu item is disabled for them).
    fn revert_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id() else {
            return;
        };
        let Some(document) = self.tab_document(tab_id) else {
            return;
        };
        let (has_path, save_in_flight, modified) = {
            let shared = document.shared();
            (
                shared.path.is_some(),
                shared.save_in_flight,
                shared.history.is_modified(),
            )
        };
        if !has_path {
            return;
        }
        if save_in_flight {
            self.set_status_message("Wait for the save to finish, then revert", false, cx);
            return;
        }
        if modified {
            self.pending_revert = Some(PendingRevert {
                tab_id,
                error: None,
            });
            window.focus(&self.modal_handle, cx);
            cx.notify();
        } else {
            self.start_revert(tab_id, cx);
        }
    }

    fn confirm_revert(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_revert else {
            return;
        };
        let tab_id = pending.tab_id;
        self.start_revert(tab_id, cx);
    }

    fn cancel_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_revert = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Read the tab's file in the background. The buffer text at read
    /// start is captured so a direct (unconfirmed) revert can refuse
    /// to discard typing that raced the read; a confirmed revert holds
    /// the modal, which blocks editor input until the read lands.
    fn start_revert(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(document) = self.tab_document(tab_id) else {
            return;
        };
        let Some(path) = document.path_clone() else {
            return;
        };
        let before = document.buffer().to_string();
        cx.spawn(async move |this, cx| {
            let read_path = path.clone();
            let result = cx
                .background_spawn(async move { read_text_file(&read_path) })
                .await;
            this.update(cx, |view, cx| {
                view.apply_revert_result(tab_id, before, result, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Fold a finished revert read back into its tab. On failure the
    /// confirmation modal (when open) stays up with the error; a
    /// direct revert reports in the status bar instead.
    fn apply_revert_result(
        &mut self,
        tab_id: u64,
        before: String,
        result: Result<LoadedText, FileError>,
        cx: &mut Context<Self>,
    ) {
        let modal_covers = self
            .pending_revert
            .as_ref()
            .map(|pending| pending.tab_id == tab_id)
            .unwrap_or(false);
        match result {
            Ok(loaded) => {
                let Some(document) = self.tab_document(tab_id) else {
                    if modal_covers {
                        self.pending_revert = None;
                    }
                    return; // Tab closed while reading; drop the result.
                };
                if !modal_covers && document.buffer().to_string() != before {
                    self.set_status_message(
                        "Revert cancelled: the tab changed while reading the file",
                        true,
                        cx,
                    );
                    cx.notify();
                    return;
                }
                let shared = std::rc::Rc::clone(&document.shared);
                let title = document.title_string();
                self.reload_shared_from_text(&shared, loaded.text, loaded.has_bom);
                self.clamp_tabs_sharing(&shared);
                if modal_covers {
                    self.pending_revert = None;
                    self.refocus_editor = true;
                }
                self.title_cache = None;
                self.set_status_message(format!("Reverted {title}"), false, cx);
            }
            Err(error) => {
                eprintln!("Fasditor: could not revert: {error}");
                let message = format!("Could not read the file. ({error})");
                if modal_covers && let Some(pending) = &mut self.pending_revert {
                    pending.error = Some(message);
                } else {
                    self.set_status_message(message, true, cx);
                }
            }
        }
        cx.notify();
    }

    /// Reload every view sharing a model from replacement text (Revert),
    /// clamping each view's caret/scroll into the new buffer.
    fn reload_shared_from_text(
        &mut self,
        shared: &std::rc::Rc<std::cell::RefCell<SharedFile>>,
        text: String,
        has_bom: bool,
    ) {
        shared.borrow_mut().reload_from_text(text, has_bom);
        for tab in self
            .groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
        {
            if let TabState::Ready(document) = &mut tab.state
                && std::rc::Rc::ptr_eq(&document.shared, shared)
            {
                document.clamp_view();
            }
        }
    }

    /// Clamp scroll for every view sharing a model after its text changed.
    fn clamp_tabs_sharing(&mut self, shared: &std::rc::Rc<std::cell::RefCell<SharedFile>>) {
        let ids: Vec<u64> = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .filter_map(|tab| match &tab.state {
                TabState::Ready(document) if std::rc::Rc::ptr_eq(&document.shared, shared) => {
                    Some(tab.id)
                }
                _ => None,
            })
            .collect();
        for id in ids {
            self.clamp_tab_scroll(id);
        }
    }

    /// Give a tab a path (Save As for untitled tabs) and fresh detection.
    /// Every split view sharing the file gets the same path/title/language.
    fn assign_path(&mut self, tab_id: u64, path: PathBuf) {
        let tab_path = path.clone();
        let shared = match self.tab_by_id_mut(tab_id) {
            Some(document) => {
                let title = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                let language = Language::from_extension(
                    path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                );
                let shared = std::rc::Rc::clone(&document.shared);
                {
                    let mut model = document.shared_mut();
                    model.title = title;
                    model.language = language;
                    model.path = Some(path);
                    model.has_bom = false;
                }
                document.invalidate_syntax();
                shared
            }
            None => return,
        };
        for tab in self
            .groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
        {
            let same = match &tab.state {
                TabState::Ready(document) => std::rc::Rc::ptr_eq(&document.shared, &shared),
                _ => false,
            };
            if same {
                tab.path = Some(tab_path.clone());
            }
        }
        self.title_cache = None;
    }

    /// Save As picker for an untitled tab being closed: on choosing a path,
    /// assign it and save; the pending close completes from the save result.
    fn save_as_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let suggested = self
            .tab_document(tab_id)
            .map(|document| document.title_string())
            .unwrap_or_default();
        let dir = self
            .project_root
            .clone()
            .filter(|root| !root.as_os_str().is_empty())
            .unwrap_or_else(home_dir);
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = picker.await {
                this.update(cx, |view, cx| {
                    view.assign_path(tab_id, path);
                    view.start_save(tab_id, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Modal "Save": filed tabs save in place; untitled tabs go through the
    /// Save As picker first. The close completes in `apply_save_result`.
    fn confirm_close_save(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_close else {
            return;
        };
        let tab_id = pending.tab_id;
        let has_path = self
            .tab_document(tab_id)
            .map(|document| document.path_clone().is_some())
            .unwrap_or(false);
        if has_path {
            self.start_save(tab_id, cx);
        } else {
            self.save_as_tab(tab_id, cx);
        }
    }

    /// Run one registered command (from a menu or a shortcut). Menu-driven
    /// calls close the menu first; keyboard calls find it already closed.
    fn dispatch_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        use CommandId::*;
        // The Theme row toggles its flyout instead of closing the menu.
        if id == CommandId::Appearance {
            self.appearance_open = !self.appearance_open;
            cx.notify();
            return;
        }
        self.open_menu = None;
        self.appearance_open = false;
        match id {
            NewFile => self.new_untitled(cx),
            OpenFile => self.prompt_open_file(cx),
            OpenFolder => self.prompt_open_folder(cx),
            CloseFolder => self.close_folder(cx),
            Save => self.save_document(cx),
            SaveAs => {
                if let Some(tab_id) = self.active_tab_id() {
                    self.save_as_tab(tab_id, cx);
                }
            }
            SaveAll => self.save_all(cx),
            NewWindow => match std::env::current_exe() {
                Ok(exe) => {
                    // --new-window: blank start, no session restore and
                    // no session writes (see StartupData::fresh_window).
                    if let Err(error) = std::process::Command::new(exe).arg("--new-window").spawn()
                    {
                        self.set_status_message(
                            format!("Could not open a new window. ({error})"),
                            true,
                            cx,
                        );
                    }
                }
                Err(error) => {
                    self.set_status_message(
                        format!("Could not open a new window. ({error})"),
                        true,
                        cx,
                    );
                }
            },
            CloseWindow | Exit => {
                if self.begin_window_close(window, cx) {
                    self.cache_window_bounds(window);
                    self.save_session_on_close();
                    if let Some(server) = self.live_server.take() {
                        server.stop();
                    }
                    window.remove_window();
                }
            }
            CloseFile => {
                let group_index = self.active_group;
                if !self.groups[group_index].tabs.is_empty() {
                    let active = self.groups[group_index].active;
                    self.close_tab(group_index, active, window, cx);
                }
            }
            RevertFile => self.revert_file(window, cx),
            CloseAllFiles => self.close_all_files(window, cx),
            Undo => {
                self.undo(cx);
                self.scroll_caret_into_view();
            }
            Redo => {
                self.redo(cx);
                self.scroll_caret_into_view();
            }
            Cut => self.cut_selection(cx),
            Copy => self.copy_selection(cx),
            Paste => self.paste(cx),
            SelectAll => self.select_all_doc(cx),
            Find => self.open_find(false, window, cx),
            FindNext => {
                if self.prompt.is_none() {
                    self.open_find(false, window, cx);
                }
                self.find_nav(true, cx);
            }
            FindPrevious => {
                if self.prompt.is_none() {
                    self.open_find(false, window, cx);
                }
                self.find_nav(false, cx);
            }
            Replace => self.open_find(true, window, cx),
            ReplaceNext => {
                if !matches!(
                    self.prompt.as_ref().map(|p| p.kind),
                    Some(crate::editor::PromptKind::Replace)
                ) {
                    self.open_find(true, window, cx);
                }
                self.refresh_matches();
                self.replace_current(cx);
            }
            ReplaceAll => {
                if !matches!(
                    self.prompt.as_ref().map(|p| p.kind),
                    Some(crate::editor::PromptKind::Replace)
                ) {
                    self.open_find(true, window, cx);
                }
                self.refresh_matches();
                self.replace_all_matches(cx);
            }
            ToggleMatchCase => {
                if let Some(prompt) = &mut self.prompt
                    && prompt.kind != PromptKind::Input
                {
                    prompt.match_case = !prompt.match_case;
                    cx.notify();
                }
            }
            ToggleRegex => {
                if let Some(prompt) = &mut self.prompt
                    && prompt.kind != PromptKind::Input
                {
                    prompt.regex = !prompt.regex;
                    cx.notify();
                }
            }
            ToggleWholeWord => {
                if let Some(prompt) = &mut self.prompt
                    && prompt.kind != PromptKind::Input
                {
                    prompt.whole_word = !prompt.whole_word;
                    cx.notify();
                }
            }
            GoToLine => self.open_go_to_line(window, cx),
            // The Appearance row itself only hosts the flyout (hover).
            Appearance => {}
            AppearanceDark => self.set_theme_kind(ThemeKind::Dark, cx),
            AppearanceLight => self.set_theme_kind(ThemeKind::Light, cx),
            OpenThemesFolder => match crate::settings::themes_dir() {
                Some(dir) => {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(error) = open_folder_window(&dir) {
                        eprintln!("Fasditor: could not open the themes folder ({error})");
                        self.set_status_message("Could not open the themes folder", true, cx);
                    }
                }
                None => self.set_status_message("No app-data folder available", true, cx),
            },
            UserTheme(index) => self.select_user_theme(index, cx),
            WordWrap => {
                self.settings.word_wrap = !self.settings.word_wrap;
                crate::settings::save_settings(&self.settings);
                if self.settings.word_wrap {
                    // Wrapped text never scrolls horizontally.
                    for tab in self
                        .groups
                        .iter_mut()
                        .flat_map(|group| group.tabs.iter_mut())
                    {
                        if let TabState::Ready(document) = &mut tab.state {
                            document.scroll_x = 0.0;
                        }
                    }
                }
                cx.notify();
            }
            ZoomIn => self.set_font_size(self.font_size + 1.0, cx),
            ZoomOut => self.set_font_size(self.font_size - 1.0, cx),
            ZoomReset => self.set_font_size(FONT_SIZE, cx),
            Terminal => self.open_terminal(cx),
            ViewLicense => cx.open_url("https://github.com/tasinone/Fasditor/blob/main/LICENSE"),
            About => {
                self.about_open = true;
                window.focus(&self.modal_handle, cx);
                cx.notify();
            }
            ToggleSidebar => self.toggle_sidebar(cx),
            ToggleTheme => {
                let next = match self.theme_kind {
                    ThemeKind::Dark => ThemeKind::Light,
                    ThemeKind::Light => ThemeKind::Dark,
                };
                self.set_theme_kind(next, cx);
            }
            CycleTabNext => self.cycle_tab(1, cx),
            CycleTabPrevious => self.cycle_tab(-1, cx),
            RenameSelected => self.open_rename(window, cx),
            SplitRight => self.split_right(cx),
            FocusGroup1 => self.focus_group_number(0, cx),
            FocusGroup2 => self.focus_group_number(1, cx),
            FocusGroup3 => self.focus_group_number(2, cx),
            Fold => self.fold_at_caret(cx),
            Unfold => self.unfold_at_caret(cx),
        }
    }

    /// Save every tab that has a path; untitled tabs are reported, not
    /// prompted one-by-one yet.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .map(|tab| tab.id)
            .collect();
        let mut skipped = 0;
        let mut untitled_modified: Vec<u64> = Vec::new();
        for id in ids {
            match self.tab_document(id) {
                // Untitled tabs are asked for a path one by one below.
                Some(document) if document.path_clone().is_none() && document.is_modified() => {
                    untitled_modified.push(id);
                }
                Some(document) if document.path_clone().is_none() => {}
                _ => {
                    if !self.start_save(id, cx) {
                        skipped += 1;
                    }
                }
            }
        }
        if let Some(first) = untitled_modified.first().copied() {
            self.save_as_tab(first, cx);
            if untitled_modified.len() > 1 {
                self.set_status_message(
                    "More untitled tabs to save — press Ctrl+S for the next one",
                    false,
                    cx,
                );
            }
        } else if skipped > 0 {
            self.set_status_message(
                "Some tabs have no file yet — use Save As for those",
                false,
                cx,
            );
        }
    }

    fn select_all_doc(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        let next = movement::select_all(&document.buffer(), document.selection, false);
        self.move_selection(next, cx);
        self.scroll_caret_into_view();
    }

    fn set_theme_kind(&mut self, kind: ThemeKind, cx: &mut Context<Self>) {
        if self.active_user_theme.is_none() && self.theme_kind == kind {
            return;
        }
        self.active_user_theme = None;
        self.settings.theme_file = None;
        self.theme_kind = kind;
        self.theme = match kind {
            ThemeKind::Dark => self.dark_theme.clone(),
            ThemeKind::Light => self.light_theme.clone(),
        };
        self.settings.theme = Some(kind);
        crate::settings::save_settings(&self.settings);
        // Cached shaped lines bake in the previous theme's colors.
        self.line_cache.clear();
        cx.notify();
    }

    /// Activate a loaded user theme by index and persist the choice.
    fn select_user_theme(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(user) = self.user_themes.get(index) else {
            return;
        };
        self.theme = user.theme.clone();
        self.theme_kind = user.theme.kind;
        self.active_user_theme = Some(user.file_name.clone());
        self.settings.theme_file = Some(user.file_name.clone());
        crate::settings::save_settings(&self.settings);
        self.line_cache.clear();
        cx.notify();
    }

    /// Re-read the themes folder (on Theme flyout open, so themes dropped
    /// in while the app runs appear without a restart). When the active
    /// user theme still exists its fresh copy takes over immediately.
    fn reload_user_themes(&mut self) {
        let Some(dir) = crate::settings::themes_dir() else {
            return;
        };
        let themes = crate::theme::load_user_themes(&dir, &self.dark_theme, &self.light_theme);
        if let Some(file_name) = &self.active_user_theme
            && let Some(user) = themes.iter().find(|user| &user.file_name == file_name)
        {
            self.theme = user.theme.clone();
            self.theme_kind = user.theme.kind;
            self.line_cache.clear();
        }
        self.user_themes = themes;
    }

    /// Set the code font size (zoom, code area only), re-measuring the
    /// monospace advance so caret and scroll math stay in sync with the
    /// shaped text. Persisted like every other setting.
    fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        let size = size.clamp(FONT_MIN_SIZE, FONT_MAX_SIZE);
        if (size - self.font_size).abs() < f32::EPSILON {
            return;
        }
        self.font_size = size;
        if let Some(advance) = crate::font::advance_at(cx, &self.font.family, size) {
            self.font.advance = advance;
        }
        self.line_cache.clear();
        self.settings.font_size = size;
        crate::settings::save_settings(&self.settings);
        cx.notify();
    }

    /// Recompute the active document's fold ranges after edits (revision
    /// change), pruning folded starts that no longer exist.
    fn refresh_folds(&mut self) {
        // Every group's active document: inactive columns need their folds
        // too (hidden lines and chevrons), not just the focused one.
        for group in &mut self.groups {
            let Some(tab) = group.tabs.get_mut(group.active) else {
                continue;
            };
            let TabState::Ready(document) = &mut tab.state else {
                continue;
            };
            let revision = document.history().revision();
            if document.folds_revision == Some(revision) {
                continue;
            }
            let ranges = fold_ranges(&document.buffer());
            document.folds = ranges;
            document.folds_revision = Some(revision);
            let folds = &document.folds;
            document
                .folded
                .retain(|start| folds.iter().any(|fold| fold.start_line == *start));
        }
    }

    /// Fold or unfold the block starting at `line`. Folding rescues a caret
    /// inside the block to the end of the start line.
    fn toggle_fold_at(&mut self, line: usize, cx: &mut Context<Self>) {
        let caret = self.document().map(|document| document.selection.head());
        if let Some(document) = self.document_mut() {
            let Some(end) = document.fold_end_at(line) else {
                return;
            };
            if document.folded.contains(&line) {
                document.folded.remove(&line);
            } else {
                document.folded.insert(line);
                if let Some(head) = caret {
                    let caret_line = document.buffer().line_of(head);
                    if caret_line > line && caret_line <= end {
                        let target = document.buffer().line_content_bounds(line).end;
                        document.selection = Selection::caret(target);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Fold the innermost unfolded block containing the caret (VS Code's
    /// Ctrl+Shift+[). Lines inside an already-folded block are hidden, so
    /// the caret can only sit in an unfolded block or on a fold's start.
    fn fold_at_caret(&mut self, cx: &mut Context<Self>) {
        let start = self.document().and_then(|document| {
            let line = document.buffer().line_of(document.selection.head());
            document
                .folds
                .iter()
                .filter(|fold| {
                    fold.start_line <= line
                        && line <= fold.end_line
                        && !document.folded.contains(&fold.start_line)
                })
                .min_by_key(|fold| fold.end_line - fold.start_line)
                .map(|fold| fold.start_line)
        });
        if let Some(start) = start {
            self.toggle_fold_at(start, cx);
        }
    }

    /// Unfold the innermost folded block containing the caret
    /// (Ctrl+Shift+]). When the caret is on the start line of nested
    /// folded blocks, the outermost one opens first.
    fn unfold_at_caret(&mut self, cx: &mut Context<Self>) {
        let start = self.document().and_then(|document| {
            let line = document.buffer().line_of(document.selection.head());
            document
                .folds
                .iter()
                .filter(|fold| {
                    fold.start_line <= line
                        && line <= fold.end_line
                        && document.folded.contains(&fold.start_line)
                })
                .max_by_key(|fold| fold.end_line - fold.start_line)
                .map(|fold| fold.start_line)
        });
        if let Some(start) = start {
            self.toggle_fold_at(start, cx);
        }
    }

    /// After a logical-line vertical move, walk the head out of any folded
    /// block it landed in (wrapped moves already skip hidden lines).
    fn skip_hidden_selection(
        &self,
        document: &Document,
        next: Selection,
        direction: isize,
        extend: bool,
    ) -> Selection {
        if direction == 0 {
            return next;
        }
        let head = next.head();
        let line = document.buffer().line_of(head);
        if !document.is_hidden_line(line) {
            return next;
        }
        let target_line = if direction < 0 {
            document.visible_line_backward(line)
        } else {
            document.visible_line_forward(line)
        };
        let bounds = document.buffer().line_content_bounds(target_line);
        let target = if direction < 0 {
            bounds.end
        } else {
            bounds.start
        };
        Selection::new(if extend { next.anchor() } else { target }, target)
    }

    /// Open the system terminal: project folder first, then the active
    /// file's folder, then home (spec order).
    fn open_terminal(&mut self, cx: &mut Context<Self>) {
        let dir = self
            .project_root
            .clone()
            .or_else(|| {
                self.document()
                    .and_then(|document| document.path_clone())
                    .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
            })
            .unwrap_or_else(home_dir);
        if let Err(error) = spawn_terminal(&dir) {
            self.set_status_message(format!("Could not open terminal. ({error})"), true, cx);
        }
    }

    /// Show or hide the sidebar (status-bar icon and Ctrl+B share this).
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        if self.sidebar_visible {
            self.refresh_external_changes(cx);
        }
        self.save_settings_now();
        cx.notify();
    }

    /// Sync the live sidebar fields into the settings struct and write the
    /// file. Called only on discrete changes (toggle, drag end, reset),
    /// never during a drag, so saving stays rare.
    fn save_settings_now(&mut self) {
        self.settings.sidebar_visible = self.sidebar_visible;
        self.settings.sidebar_width = self.sidebar_width;
        crate::settings::save_settings(&self.settings);
    }

    /// Start closing the window. Returns true when the close may proceed
    /// (no modified tabs); otherwise confirms the modified tabs one by
    /// one via the close modal and returns false to veto the close.
    pub fn begin_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_menu = None;
        self.appearance_open = false;
        match self.first_modified_tab() {
            Some((group_index, index)) => {
                self.close_window_pending = true;
                self.close_tab(group_index, index, window, cx);
                false
            }
            None => {
                self.close_window_pending = false;
                // The OS-close path (Alt+F4/taskbar) closes the window
                // right after this returns true, with no other code
                // running — persist here so last-closed wins for
                // fresh windows too. The command path saves again
                // after this (same content, harmless).
                self.cache_window_bounds(window);
                self.save_session_on_close();
                true
            }
        }
    }

    fn first_modified_tab(&self) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(group_index, group)| {
            group
                .tabs
                .iter()
                .position(|tab| {
                    matches!(&tab.state, TabState::Ready(document) if document.history().is_modified())
                })
                .map(|index| (group_index, index))
        })
    }

    /// Continue a window close after one modified tab was resolved:
    /// confirm the next modified tab, or actually close when none remain.
    fn continue_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.first_modified_tab() {
            Some((group_index, index)) => self.close_tab(group_index, index, window, cx),
            None => {
                self.close_window_pending = false;
                self.cache_window_bounds(window);
                self.save_session_on_close();
                if let Some(server) = self.live_server.take() {
                    server.stop();
                }
                window.remove_window();
            }
        }
    }

    fn confirm_close_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_close.take() {
            self.remove_tab_by_id(pending.tab_id);
        }
        if self.close_window_pending {
            self.continue_window_close(window, cx);
            return;
        }
        if self.close_all_pending {
            self.continue_close_all(window, cx);
            return;
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn confirm_close_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_close = None;
        // Cancelling aborts any whole-window close in progress.
        self.close_window_pending = false;
        self.resume_window_close = false;
        self.close_all_pending = false;
        self.resume_close_all = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Close every tab in every group. Clean tabs close immediately;
    /// modified ones are confirmed one by one through the same modal
    /// flow as a window close, and cancelling stops the rest.
    fn close_all_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut clean_ids = Vec::new();
        let mut any_modified = false;
        for tab in self.groups.iter().flat_map(|group| group.tabs.iter()) {
            match &tab.state {
                TabState::Ready(document) if document.history().is_modified() => {
                    any_modified = true
                }
                _ => clean_ids.push(tab.id),
            }
        }
        for tab_id in clean_ids {
            self.remove_tab_by_id(tab_id);
        }
        if any_modified {
            self.close_all_pending = true;
            self.continue_close_all(window, cx);
        } else {
            self.collapse_after_close_all();
            self.save_session_now();
            cx.notify();
        }
    }

    /// After Close All Files every group is empty; keep exactly one
    /// full-width editor instead of a row of empty columns keeping
    /// their old split shares.
    fn collapse_after_close_all(&mut self) {
        if self.groups.iter().all(|group| group.tabs.is_empty()) {
            self.groups.truncate(1);
            self.groups[0].width_weight = 1.0;
            self.groups[0].active = 0;
            self.active_group = 0;
            self.viewport = self.groups[0].viewport;
        }
    }

    /// Confirm the next remaining modified tab for Close All Files, or
    /// finish the sequence when none are left.
    fn continue_close_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .find_map(|tab| match &tab.state {
                TabState::Ready(document) if document.history().is_modified() => Some(tab.id),
                _ => None,
            });
        match next {
            Some(tab_id) => {
                self.pending_close = Some(PendingClose {
                    tab_id,
                    error: None,
                });
                window.focus(&self.modal_handle, cx);
                cx.notify();
            }
            None => {
                self.close_all_pending = false;
                self.collapse_after_close_all();
                self.save_session_now();
                cx.notify();
            }
        }
    }

    /// Start a syntax parse for one group's active tab when its buffer
    /// revision has moved past the last parsed one. Small buffers with an
    /// existing tree parse synchronously so this frame paints fresh colours;
    /// larger or first parses run on a background thread. Called from every
    /// render for every group — renders only happen after edits or a finished
    /// parse, so this never polls.
    fn maybe_reparse_group(&mut self, group_index: usize, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get(group_index) else {
            return;
        };
        let Some(document) = group.document() else {
            return;
        };
        let shared = std::rc::Rc::clone(&document.shared);
        let (parse_in_flight, language, revision, parsed, has_tree, sync_needed, byte_len) = {
            let shared = shared.borrow();
            (
                shared.parse_in_flight,
                shared.language,
                shared.history.revision(),
                shared.parsed_revision,
                shared.syntax_tree.is_some(),
                shared.sync_parse_needed,
                shared.buffer.byte_len(),
            )
        };
        if parse_in_flight || !crate::highlight::is_enabled(language) {
            return;
        }
        if parsed == Some(revision) {
            return;
        }
        if (has_tree || sync_needed) && byte_len <= SYNC_PARSE_LIMIT {
            let old_tree = shared.borrow_mut().syntax_tree.take();
            let new_tree = {
                let shared = shared.borrow();
                crate::highlight::parse_tree(language, &shared.buffer, old_tree)
            };
            let mut shared = shared.borrow_mut();
            shared.syntax_tree = new_tree;
            shared.pending_tree_edits.clear();
            shared.parsed_revision = Some(revision);
            shared.syntax_generation = shared.syntax_generation.wrapping_add(1);
            shared.sync_parse_needed = false;
            return;
        }
        // Clone the rope and tree (cheap, shared handles) and parse on the
        // background thread, so a large file is never copied or flattened on
        // the UI thread and the stored tree keeps painting while it runs.
        let (buffer, tree, epoch) = {
            let mut shared = shared.borrow_mut();
            shared.pending_tree_edits.clear();
            let epoch = shared.parse_epoch;
            shared.parse_in_flight = true;
            (shared.buffer.clone(), shared.syntax_tree.clone(), epoch)
        };
        cx.spawn(async move |this, cx| {
            let tree = cx
                .background_spawn(
                    async move { crate::highlight::parse_tree(language, &buffer, tree) },
                )
                .await;
            this.update(cx, |view, cx| {
                view.apply_parse(shared, revision, epoch, tree, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Fold a finished parse back into the shared file. The tree is the
    /// incremental base for the next parse; visible lines are re-queried from
    /// it when the paint pass asks for spans.
    fn apply_parse(
        &mut self,
        shared: std::rc::Rc<std::cell::RefCell<SharedFile>>,
        revision: u64,
        epoch: u64,
        tree: Option<tree_sitter::Tree>,
        cx: &mut Context<Self>,
    ) {
        let applied = shared
            .borrow_mut()
            .apply_parse_result(revision, epoch, tree);
        if applied {
            cx.notify();
        }
    }

    /// Highlight spans for one group's visible lines, queried from the rope
    /// and cached until the text, tree or visible range changes.
    pub fn visible_highlight_spans(
        &mut self,
        group: usize,
        rows_visible: usize,
    ) -> Arc<Vec<crate::highlight::Span>> {
        let Some(group) = self.groups.get_mut(group) else {
            return Arc::new(Vec::new());
        };
        let active = group.active;
        let Some(tab) = group.tabs.get_mut(active) else {
            return Arc::new(Vec::new());
        };
        let TabState::Ready(document) = &mut tab.state else {
            return Arc::new(Vec::new());
        };
        let (start_byte, end_byte) = {
            let buffer = document.buffer();
            let last_line = buffer.line_count().saturating_sub(1);
            let first_line = document.scroll_line.min(last_line);
            let last_visible = (first_line + rows_visible.max(1).saturating_sub(1)).min(last_line);
            let start_char = buffer.line_content_bounds(first_line).start;
            let end_char = buffer.line_content_bounds(last_visible).end;
            (
                buffer.byte_of_char(start_char),
                buffer.byte_of_char(end_char),
            )
        };
        document.highlight_spans_for_range(start_byte..end_byte)
    }

    fn note_edit(&mut self, info: &EditInfo) {
        // Keep the kept tree in sync: tree-sitter requires every edit since
        // the tree was parsed to be applied with `Tree::edit` before the tree
        // is reused, or the next parse reuses stale structure. Edits made
        // while a parse is running (tree checked out) are queued and applied
        // on its return.
        let edit = crate::highlight::input_edit(
            info.start_byte,
            info.start_point,
            &info.removed,
            &info.inserted,
        );
        let Some(document) = self.document_mut() else {
            return;
        };
        {
            let mut shared = document.shared_mut();
            if let Some(tree) = &mut shared.syntax_tree {
                tree.edit(&edit);
                shared.syntax_generation = shared.syntax_generation.wrapping_add(1);
            }
            if shared.parse_in_flight {
                shared.pending_tree_edits.push(edit);
            }
        }
        document.visible_highlights = None;
        document.note_edit_longest(info);
        document.note_edit_folds(info);
        self.clamp_sister_views_after_change();
    }

    /// After an edit or undo/redo in one view, keep every other view of the
    /// same file valid: clamp caret/scroll into the new buffer and drop view
    /// highlight caches (their carets must never point past the text).
    fn clamp_sister_views_after_change(&mut self) {
        let Some(tab_id) = self.active_tab_id() else {
            return;
        };
        let Some(shared) = self
            .tab_document(tab_id)
            .map(|document| std::rc::Rc::clone(&document.shared))
        else {
            return;
        };
        let (len, last_line) = {
            let shared = shared.borrow();
            (
                shared.buffer.len_chars(),
                shared.buffer.line_count().saturating_sub(1),
            )
        };
        for tab in self
            .groups
            .iter_mut()
            .flat_map(|group| group.tabs.iter_mut())
        {
            if tab.id == tab_id {
                continue;
            }
            if let TabState::Ready(document) = &mut tab.state
                && std::rc::Rc::ptr_eq(&document.shared, &shared)
            {
                document.selection = Selection::new(
                    document.selection.anchor().min(len),
                    document.selection.head().min(len),
                );
                if document.scroll_line > last_line {
                    document.scroll_line = last_line;
                    document.scroll_seg = 0;
                }
                document.marked_utf16 = None;
                document.visible_highlights = None;
            }
        }
    }

    fn move_selection(&mut self, next: Selection, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        if document.selection != next {
            document.history_mut().break_coalescing();
            document.selection = next;
            cx.notify();
        }
    }

    fn viewport_rows(&self) -> usize {
        (self.viewport.1 / self.line_height()).max(1.0) as usize
    }

    /// Visual rows the paint pass fills for a group: ceil, because
    /// the partial bottom row is painted too. Scrollbar thumb geometry
    /// and drag mapping share this count.
    fn paint_rows(&self, group_index: usize) -> usize {
        let vh = self
            .groups
            .get(group_index)
            .map_or(0.0, |group| group.viewport.1);
        ((vh / self.line_height()).ceil() as usize).max(1)
    }

    /// Clamp a tab's scroll position to `max_scroll_start` for its
    /// group. Used after external text replacement (revert, sister
    /// sync, session restore), where the kept scroll position may
    /// point past the new end.
    fn clamp_tab_scroll(&mut self, tab_id: u64) {
        let Some(group_index) = self
            .groups
            .iter()
            .position(|group| group.tabs.iter().any(|tab| tab.id == tab_id))
        else {
            return;
        };
        let max_start = {
            let Some(group) = self.groups.get(group_index) else {
                return;
            };
            let Some(document) = group.document() else {
                return;
            };
            let line_count = document.buffer().line_count();
            let max_chars = if self.settings.word_wrap {
                self.wrap_max_chars_at(group_index, line_count, group.viewport.0)
            } else {
                0
            };
            document.max_scroll_start(self.settings.word_wrap, max_chars)
        };
        if let Some(document) = self.tab_by_id_mut(tab_id)
            && (document.scroll_line, document.scroll_seg) > max_start
        {
            document.scroll_line = max_start.0;
            document.scroll_seg = max_start.1;
        }
    }

    /// Keep the caret visible with a few lines of vertical margin, and in view
    /// horizontally.
    fn scroll_caret_into_view(&mut self) {
        if self.settings.word_wrap {
            self.scroll_caret_into_view_wrapped();
            return;
        }
        // Vertical first: keep a few lines of margin around the caret.
        let longest_chars = self.active_longest_chars();
        let Some((caret_line, caret_col, max_line)) = self.document().map(|document| {
            let caret_line = document.buffer().line_of(document.selection.head());
            let content = document.buffer().line_content_bounds(caret_line);
            let caret_col = document.selection.head().saturating_sub(content.start);
            let max_line = document.max_scroll_start(false, 0).0;
            (caret_line, caret_col, max_line)
        }) else {
            return;
        };

        let visible = self.viewport_rows();
        let margin = SCROLL_MARGIN_LINES.min(visible / 2);
        if let Some(document) = self.document_mut() {
            if caret_line < document.scroll_line + margin {
                document.scroll_line = caret_line.saturating_sub(margin);
            } else if caret_line + margin >= document.scroll_line + visible {
                document.scroll_line = (caret_line + margin + 1).saturating_sub(visible);
            }
            // The caret never sits past the last visible line, so
            // this only guards the margin overshoot.
            document.scroll_line = document.scroll_line.min(max_line);
        }

        self.reclamp_horizontal(caret_line, caret_col, longest_chars);
    }

    /// Word-wrap counterpart of the vertical half of `scroll_caret_into_view`:
    /// same margin, measured in visual rows between the scroll position and
    /// the caret's segment.
    fn scroll_caret_into_view_wrapped(&mut self) {
        let Some(document) = self.document() else {
            return;
        };
        let line_count = document.buffer().line_count();
        let max_chars = self.wrap_max_chars(line_count);
        let from = self.clamped_scroll(document);
        let (caret_line, caret_seg, _range, _col) = self.caret_visual(document);
        let offset = self.visual_rows_between(document, from, (caret_line, caret_seg));
        let visible = self.viewport_rows() as isize;
        let margin = SCROLL_MARGIN_LINES.min(self.viewport_rows() / 2) as isize;
        let adjust = if offset < margin {
            offset - margin
        } else if offset + margin >= visible {
            offset + margin + 1 - visible
        } else {
            0
        };
        if let Some(document) = self.document_mut() {
            document.scroll_x = 0.0;
            if adjust != 0 {
                Self::scroll_visual_by(document, max_chars, adjust);
            }
        }
    }

    /// Clamp the current `scroll_x` and, only if the caret falls outside the text
    /// viewport, move it just far enough with ~3 chars of margin.
    fn reclamp_horizontal(&mut self, caret_line: usize, caret_col: usize, longest_chars: usize) {
        if self.settings.word_wrap {
            // Wrapped text never scrolls horizontally.
            if let Some(document) = self.document_mut() {
                document.scroll_x = 0.0;
            }
            return;
        }
        let Some((gutter, current_x)) = self.document().map(|document| {
            (
                self.gutter_width(document.buffer().line_count()),
                document.scroll_x,
            )
        }) else {
            return;
        };

        let advance = self.advance();
        let width = self.viewport.0;
        let new_x = if width <= 0.0 {
            0.0
        } else {
            let text_x0 = gutter + TEXT_PADDING;
            let longest_px = text_x0 + longest_chars as f32 * advance;
            // Caret position in text-local pixels (independent of current scroll).
            let caret_px = text_x0 + caret_col as f32 * advance;
            let _ = caret_line;
            fasditor_core::scroll_x_for_caret(
                current_x,
                caret_px,
                text_x0,
                width,
                3.0 * advance,
                CARET_WIDTH,
                longest_px,
            )
        };
        if let Some(document) = self.document_mut() {
            document.scroll_x = new_x;
        }
    }

    /// Longest line in the active document, in chars. This is THE
    /// source for every horizontal-scroll maximum (wheel clamp,
    /// caret reclamp, resize, thumb geometry, thumb drag): the
    /// revision-gated whole-file cache behind the horizontal thumb.
    /// It previously scanned only the visible lines here, so the
    /// wheel stopped after a few characters and caret moves snapped
    /// a thumb-dragged scroll back, while the thumb (whole-file)
    /// promised far more range.
    fn active_longest_chars(&mut self) -> usize {
        self.refresh_scrollbar_longest(self.active_group);
        self.document()
            .and_then(|document| document.shared().longest_cache.map(|(_, longest)| longest))
            .unwrap_or(0)
    }

    /// `(caret column, longest line length in chars, caret line)`.
    fn caret_and_longest(&mut self) -> Option<(usize, usize, usize)> {
        let longest = self.active_longest_chars();
        let document = self.document()?;
        let caret_line = document.buffer().line_of(document.selection.head());
        let content = document.buffer().line_content_bounds(caret_line);
        let caret_col = document.selection.head().saturating_sub(content.start);
        Some((caret_col, longest, caret_line))
    }

    /// Re-clamp after a resize so no dead space is left on the left edge.
    pub fn on_resize(&mut self, width: f32, height: f32, group_index: usize) {
        // Prepaint calls this every frame with the same size; only an
        // actual change may reclamp (below), otherwise the caret
        // reclamp would undo wheel/drag horizontal scrolling on the
        // very next repaint (scroll right, snap back to the caret).
        let changed = self
            .groups
            .get(group_index)
            .is_none_or(|group| group.viewport != (width, height));
        if let Some(group) = self.groups.get_mut(group_index) {
            group.viewport = (width, height);
        }
        if group_index != self.active_group {
            return;
        }
        // The mirror must refresh even when the size is unchanged: render
        // resets it to the window size, and key handlers measure the caret
        // against it. Leaving the window size here made horizontal scroll
        // start only after the caret passed the whole window's right edge.
        self.viewport = (width, height);
        if !changed {
            return;
        }
        if let Some(caret_line) = self
            .document()
            .map(|document| document.buffer().line_of(document.selection.head()))
        {
            let caret_col = self
                .document()
                .map(|document| {
                    let content = document.buffer().line_content_bounds(caret_line);
                    document.selection.head().saturating_sub(content.start)
                })
                .unwrap_or(0);
            let longest = self.active_longest_chars();
            self.reclamp_horizontal(caret_line, caret_col, longest);
        }
    }

    /// Handle one key press. Returns true when the key was consumed.
    fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let extend = event.keystroke.modifiers.shift;
        let control = event.keystroke.modifiers.control;
        let alt = event.keystroke.modifiers.alt;
        let key = event.keystroke.key.as_str();
        // Any keypress dismisses the context menu; Esc only dismisses it.
        if self.context_menu.is_some() {
            self.close_context_menu(window, cx);
            if key == "escape" {
                return true;
            }
        }
        // The title-bar menu behaves the same way: Esc only dismisses it,
        // any other key closes it and then acts normally below.
        if self.open_menu.is_some() {
            self.open_menu = None;
            self.appearance_open = false;
            cx.notify();
            if key == "escape" {
                return true;
            }
        }
        // While the prompt owns input it also owns the keyboard, even
        // when focus is on the editor root rather than the prompt bar
        // itself. After clicking into the editor the prompt stays open
        // but only Esc reaches it (closing it); other keys edit the
        // document. Unhandled keys (IME input) fall through.
        if self.prompt.is_some() && !self.prompt_active_input && key == "escape" {
            self.close_prompt(window, cx);
            return true;
        }
        if self.prompt_is_active() && self.prompt_key_down(event, window, cx) {
            self.ensure_prompt_visible(window);
            return true;
        }
        // Bound commands come next, resolved from the one registry. They
        // must work with no document ready (empty window, loading tab).
        if let Some(id) = crate::commands::command_for_keystroke(key, control, extend, alt) {
            self.dispatch_command(id, window, cx);
            return true;
        }
        if self.handle_edit_key(key, control, extend, cx) {
            self.scroll_caret_into_view();
            return true;
        }
        let Some(document) = self.document() else {
            return false;
        };
        let selection = document.selection;
        let rows = self.viewport_rows();
        let next = if let Some(wrapped) = self.wrap_motion(document, key, control, extend, rows) {
            Some(wrapped)
        } else {
            let buffer = document.buffer();
            match (key, control) {
                ("left", false) => Some(movement::left(&buffer, selection, extend)),
                ("right", false) => Some(movement::right(&buffer, selection, extend)),
                ("left", true) => Some(movement::word_left(&buffer, selection, extend)),
                ("right", true) => Some(movement::word_right(&buffer, selection, extend)),
                ("up", _) => Some(movement::up(&buffer, selection, extend)),
                ("down", _) => Some(movement::down(&buffer, selection, extend)),
                ("pageup", _) => Some(movement::page_up(
                    &buffer,
                    selection,
                    extend,
                    rows.saturating_sub(1),
                )),
                ("pagedown", _) => Some(movement::page_down(
                    &buffer,
                    selection,
                    extend,
                    rows.saturating_sub(1),
                )),
                ("home", false) => Some(movement::line_start(&buffer, selection, extend)),
                ("end", false) => Some(movement::line_end(&buffer, selection, extend)),
                ("home", true) => Some(movement::document_start(&buffer, selection, extend)),
                ("end", true) => Some(movement::document_end(&buffer, selection, extend)),
                ("a", true) => Some(movement::select_all(&buffer, selection, extend)),
                _ => None,
            }
        };
        let Some(next) = next else {
            return false;
        };
        let direction = match key {
            "up" | "pageup" => -1,
            "down" | "pagedown" => 1,
            _ => 0,
        };
        let next = self.skip_hidden_selection(document, next, direction, extend);
        self.move_selection(next, cx);
        self.scroll_caret_into_view();
        true
    }

    fn handle_edit_key(
        &mut self,
        key: &str,
        control: bool,
        extend: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.document().is_none() {
            return false;
        }
        match (key, control) {
            ("backspace", false) => self.delete_unit(false, false, cx),
            ("backspace", true) => self.delete_unit(true, false, cx),
            ("delete", false) => self.delete_unit(false, true, cx),
            ("delete", true) => self.delete_unit(true, true, cx),
            ("enter", false) => self.newline(cx),
            ("z", true) => self.undo(cx),
            ("y", true) => self.redo(cx),
            ("s", true) => self.save_document(cx),
            ("c", true) => self.copy_selection(cx),
            ("x", true) => self.cut_selection(cx),
            ("v", true) => self.paste(cx),
            ("tab", false) => self.indent_selection(extend, cx),
            _ => return false,
        }
        true
    }

    /// Convert a char offset to a UTF-16 offset (O(log n) on the rope).
    fn char_to_utf16(&self, offset: usize) -> usize {
        match self.document() {
            Some(document) => document.buffer().char_to_utf16(offset),
            None => offset,
        }
    }

    /// Convert a UTF-16 offset back to a char offset, clamped to the buffer.
    fn utf16_to_char(&self, offset: usize) -> usize {
        match self.document() {
            Some(document) => document.buffer().utf16_to_char(offset),
            None => offset,
        }
    }

    /// Scroll from a wheel event: vertical normally, horizontal with Shift or a
    /// horizontal wheel. Works while the caret stays put.
    ///
    /// GPUI/Windows sign convention: a positive delta means the wheel turned
    /// up/forward (vertical) — the view must move up, i.e. the scroll offset
    /// decreases. Both axes are therefore subtracted below.
    fn scroll_wheel(
        &mut self,
        delta: ScrollDelta,
        shift: bool,
        control: bool,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let (dx, dy) = match delta {
            ScrollDelta::Lines(point) => (point.x, point.y),
            ScrollDelta::Pixels(point) => (
                f32::from(point.x) / self.line_height(),
                f32::from(point.y) / self.line_height(),
            ),
        };
        // Wheel over another column focuses that group first.
        self.focus_group_at(f32::from(position.x), f32::from(position.y));
        // Over the tab strip the wheel slides the tabs sideways.
        if self.strip_shown(self.active_group)
            && f32::from(position.y) >= TITLE_BAR_HEIGHT
            && f32::from(position.y) < TITLE_BAR_HEIGHT + TAB_STRIP_HEIGHT
            && (!self.sidebar_visible || f32::from(position.x) > self.sidebar_width + 5.0)
        {
            let group = self.active_group;
            self.scroll_tabs(group, -dy * 40.0, cx);
            return;
        }
        // Over the sidebar the wheel scrolls the tree by whole rows
        // (same sign convention as the editor: subtract).
        if self.sidebar_visible && f32::from(position.x) < self.sidebar_width {
            let max = count_visible(&self.tree_roots).saturating_sub(self.sidebar_visible_rows());
            let next = (self.tree_scroll_line as f32 - dy).clamp(0.0, max as f32) as usize;
            self.tree_scroll_line = next;
            self.wake_scrollbar(ScrollbarKind::Sidebar, cx);
            cx.notify();
            return;
        }
        // Ctrl+wheel over the editor zooms the code area (the branches above
        // already claimed the tab strip and sidebar). Positive dy (wheel
        // up/forward) zooms in, one step per notch.
        if control && dy != 0.0 {
            self.set_font_size(self.font_size + dy.signum(), cx);
            return;
        }
        // With wrap on, the wheel scrolls visual rows and never sideways.
        if self.settings.word_wrap {
            let steps = (-dy) as isize;
            if steps != 0 {
                let max_chars = self.document().map_or(1, |document| {
                    self.wrap_max_chars(document.buffer().line_count())
                });
                if let Some(document) = self.document_mut() {
                    Self::scroll_visual_by(document, max_chars, steps);
                }
                self.wake_scrollbar(ScrollbarKind::EditorV(self.active_group), cx);
            }
            cx.notify();
            return;
        }
        // A horizontal delta, or Shift held on a vertical wheel, scrolls sideways.
        let advance = self.advance();
        let width = self.viewport.0;
        // GPUI on Windows already reports Shift+wheel as a horizontal delta
        // (x, with y = 0); other platforms may keep it vertical. Sum both so
        // either convention scrolls sideways exactly once.
        let horizontal = dx + if shift { dy } else { 0.0 };
        if horizontal != 0.0 {
            let text_x0 = self.gutter_width(
                self.document()
                    .map(|d| d.buffer().line_count())
                    .unwrap_or(1),
            ) + TEXT_PADDING;
            let longest_px = self
                .caret_and_longest()
                .map(|(_, longest, _)| text_x0 + longest as f32 * advance);
            if let Some(document) = self.document_mut() {
                document.scroll_x = (document.scroll_x - horizontal * advance * 3.0).max(0.0);
                // Clamp to the actual overflow so a wheel cannot leave empty space.
                if let Some(longest_px) = longest_px {
                    document.scroll_x =
                        fasditor_core::clamp_scroll_x(document.scroll_x, longest_px, width);
                }
            }
        }

        // Vertical scrolling moves whole lines, clamped to the last
        // visible line (see max_scroll_start).
        let vertical = if shift { 0.0 } else { dy };
        let max_line = self
            .document()
            .map_or(0, |document| document.max_scroll_start(false, 0).0);
        if vertical != 0.0
            && let Some(document) = self.document_mut()
        {
            let raw = (document.scroll_line as f32 - vertical).clamp(0.0, max_line as f32) as usize;
            // Keep the first visible line visible: snap out of folds in the
            // direction of travel.
            document.scroll_line = if raw < document.scroll_line {
                document.visible_line_backward(raw)
            } else if raw > document.scroll_line {
                document.visible_line_forward(raw)
            } else {
                raw
            };
        }
        if horizontal != 0.0 {
            self.wake_scrollbar(ScrollbarKind::EditorH(self.active_group), cx);
        }
        if vertical != 0.0 {
            self.wake_scrollbar(ScrollbarKind::EditorV(self.active_group), cx);
        }
        cx.notify();
    }

    fn group_document_mut(&mut self, group_index: usize) -> Option<&mut Document> {
        let group = self.groups.get_mut(group_index)?;
        match group.tabs.get_mut(group.active).map(|tab| &mut tab.state) {
            Some(TabState::Ready(document)) => Some(document),
            _ => None,
        }
    }

    pub(crate) fn scrollbar_hover_kind(&self) -> Option<ScrollbarKind> {
        self.scrollbar_hover
    }

    /// Whether the tab-bar icon holder is drawn (any group has tabs).
    pub(crate) fn scrollbar_visible(&self, kind: ScrollbarKind) -> bool {
        match kind {
            ScrollbarKind::Sidebar => self.sidebar_scrollbar_visible,
            ScrollbarKind::EditorV(_) => self.editor_scrollbar_v_visible,
            ScrollbarKind::EditorH(_) => self.editor_scrollbar_h_visible,
        }
    }

    fn set_scrollbar_visible(&mut self, kind: ScrollbarKind, visible: bool) {
        match kind {
            ScrollbarKind::Sidebar => self.sidebar_scrollbar_visible = visible,
            ScrollbarKind::EditorV(_) => self.editor_scrollbar_v_visible = visible,
            ScrollbarKind::EditorH(_) => self.editor_scrollbar_h_visible = visible,
        }
    }

    /// Show a scrollbar and (re)start its hide countdown. The countdown
    /// is one finite timer task per wake (DECISIONS 0005 pattern); while
    /// the mouse hovers the bar the timer leaves it shown, and leaving
    /// wakes it again so the fade-out restarts then.
    fn wake_scrollbar(&mut self, kind: ScrollbarKind, cx: &mut Context<Self>) {
        let slot = kind.slot();
        self.scrollbar_seqs[slot] += 1;
        let seq = self.scrollbar_seqs[slot];
        if !self.scrollbar_visible(kind) {
            self.set_scrollbar_visible(kind, true);
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(SCROLLBAR_HIDE_MS))
                .await;
            this.update(cx, |view, cx| {
                if view.scrollbar_seqs[slot] == seq && view.scrollbar_hover != Some(kind) {
                    view.set_scrollbar_visible(kind, false);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Refresh a group's longest-line cache when its buffer revision
    /// moved (called from the element prepaint, so scrolling frames
    /// reuse the cached value).
    pub(crate) fn refresh_scrollbar_longest(&mut self, group_index: usize) {
        if self.settings.word_wrap {
            return;
        }
        let Some(document) = self.group_document_mut(group_index) else {
            return;
        };
        let shared = std::rc::Rc::clone(&document.shared);
        let (revision, cached) = {
            let shared = shared.borrow();
            (shared.history.revision(), shared.longest_cache)
        };
        if cached.is_some_and(|(cached, _)| cached == revision) {
            return;
        }
        let longest = shared.borrow().buffer.longest_line_chars();
        shared.borrow_mut().longest_cache = Some((revision, longest));
    }

    /// Thumb offset/length along each track for one editor column.
    /// Vertical uses logical lines (an approximation under wrap/folds,
    /// where the bar is indicative rather than exact).
    pub(crate) fn editor_scrollbar_geometry(&self, group_index: usize) -> EditorScrollbarGeometry {
        let empty = EditorScrollbarGeometry {
            vertical: None,
            horizontal: None,
        };
        let Some(group) = self.groups.get(group_index) else {
            return empty;
        };
        let Some(document) = group.document() else {
            return empty;
        };
        let (vw, vh) = group.viewport;
        if vw <= 0.0 || vh <= 0.0 {
            return empty;
        }
        let total = document.buffer().line_count();
        let visible_rows = self.paint_rows(group_index);
        let wrap = self.settings.word_wrap;
        let max_chars = if wrap {
            self.wrap_max_chars_at(group_index, total, vw)
        } else {
            0
        };
        let max_line = document.max_scroll_start(wrap, max_chars).0;
        let vertical = (max_line > 0).then(|| {
            // The scrollable extent covers the viewport plus the empty
            // tail below the last line (last line at top).
            let extent = max_line as f32 + visible_rows as f32;
            let thumb = (vh * visible_rows as f32 / extent).clamp(SCROLLBAR_MIN_THUMB, vh);
            let ratio = (document.scroll_line as f32 / max_line as f32).clamp(0.0, 1.0);
            ((vh - thumb) * ratio, thumb)
        });
        let horizontal = if self.settings.word_wrap {
            None
        } else {
            let text_x0 = self.gutter_width_for(group_index, total) + TEXT_PADDING;
            let view_px = vw - text_x0;
            match document.shared().longest_cache {
                Some((_, longest)) if view_px > 0.0 => {
                    // Content measured from the text start, so
                    // content - view is exactly the clamp's maximum
                    // scroll (clamp_scroll_x over longest_px) and the
                    // thumb reaches the track end with the content.
                    let content_px = longest as f32 * self.advance();
                    (content_px > view_px).then(|| {
                        let thumb =
                            (view_px * view_px / content_px).clamp(SCROLLBAR_MIN_THUMB, view_px);
                        let ratio = (document.scroll_x / (content_px - view_px)).clamp(0.0, 1.0);
                        ((view_px - thumb) * ratio, thumb)
                    })
                }
                _ => None,
            }
        };
        EditorScrollbarGeometry {
            vertical,
            horizontal,
        }
    }

    /// Which scrollbar (if any) sits under a window-space point: the
    /// 12 px strips at the sidebar's and each editor column's far
    /// edges, but only where the content actually overflows.
    fn scrollbar_hover_at(&self, position: gpui::Point<gpui::Pixels>) -> Option<ScrollbarKind> {
        let x = f32::from(position.x);
        let y = f32::from(position.y);
        if self.sidebar_visible
            && x >= self.sidebar_width - SCROLLBAR_HIT
            && x < self.sidebar_width
            && y >= TITLE_BAR_HEIGHT + 30.0
            && y < TITLE_BAR_HEIGHT + 30.0 + self.sidebar_track_height()
            && count_visible(&self.tree_roots) > self.sidebar_visible_rows()
        {
            return Some(ScrollbarKind::Sidebar);
        }
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width + 5.0
        } else {
            0.0
        };
        let mut col_x = sidebar_w;
        for (index, group) in self.groups.iter().enumerate() {
            let origin_y = TITLE_BAR_HEIGHT
                + if self.strip_shown(index) {
                    TAB_STRIP_HEIGHT
                } else {
                    0.0
                };
            let (vw, vh) = group.viewport;
            if vw > 0.0 && x >= col_x && x < col_x + vw && y >= origin_y && y < origin_y + vh {
                let geometry = self.editor_scrollbar_geometry(index);
                let line_count = group.document().map_or(1, |d| d.buffer().line_count());
                let gutter = self.gutter_width_for(index, line_count);
                if y >= origin_y + vh - SCROLLBAR_HIT
                    && x >= col_x + gutter
                    && geometry.horizontal.is_some()
                {
                    return Some(ScrollbarKind::EditorH(index));
                }
                if x >= col_x + vw - SCROLLBAR_HIT && geometry.vertical.is_some() {
                    return Some(ScrollbarKind::EditorV(index));
                }
            }
            col_x += vw;
        }
        None
    }

    fn begin_scrollbar_drag(
        &mut self,
        kind: ScrollbarKind,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let group_document = |editor: &Self, group: usize| {
            editor
                .groups
                .get(group)
                .and_then(|group| group.document())
                .map(|document| (document.scroll_line as f32, document.scroll_x))
        };
        let (start_pos, start_scroll) = match kind {
            ScrollbarKind::Sidebar => (f32::from(position.y), self.tree_scroll_line as f32),
            ScrollbarKind::EditorV(group) => (
                f32::from(position.y),
                group_document(self, group).map_or(0.0, |(line, _)| line),
            ),
            ScrollbarKind::EditorH(group) => (
                f32::from(position.x),
                group_document(self, group).map_or(0.0, |(_, scroll_x)| scroll_x),
            ),
        };
        self.scrollbar_drag = Some(ScrollbarDrag {
            kind,
            start_pos,
            start_scroll,
        });
        self.scrollbar_hover = Some(kind);
        self.wake_scrollbar(kind, cx);
    }

    fn scrollbar_drag_move(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.scrollbar_drag else {
            return;
        };
        let pos = match drag.kind {
            ScrollbarKind::EditorH(_) => f32::from(position.x),
            _ => f32::from(position.y),
        };
        let delta = pos - drag.start_pos;
        match drag.kind {
            ScrollbarKind::Sidebar => {
                // Measured list height (fallback: window estimate
                // before first paint), same basis as the thumb canvas.
                let track = self.sidebar_track_height();
                let total = count_visible(&self.tree_roots) as f32;
                if track > 0.0 && total > 0.0 {
                    let visible = self.sidebar_visible_rows() as f32;
                    let max_line = (total - visible).max(0.0);
                    self.tree_scroll_line =
                        (drag.start_scroll + delta * total / track).clamp(0.0, max_line) as usize;
                }
            }
            ScrollbarKind::EditorV(group_index) => {
                let info = self.groups.get(group_index).and_then(|group| {
                    group.document().map(|document| {
                        let line_count = document.buffer().line_count();
                        let max_chars = if self.settings.word_wrap {
                            self.wrap_max_chars_at(group_index, line_count, group.viewport.0)
                        } else {
                            0
                        };
                        (
                            group.viewport.1,
                            document.max_scroll_start(self.settings.word_wrap, max_chars),
                        )
                    })
                });
                if let Some((vh, max_start)) = info
                    && vh > 0.0
                {
                    let visible_rows = self.paint_rows(group_index) as f32;
                    let extent = max_start.0 as f32 + visible_rows;
                    let thumb = (vh * visible_rows / extent).clamp(SCROLLBAR_MIN_THUMB, vh);
                    let travel = (vh - thumb).max(1.0);
                    if let Some(document) = self.group_document_mut(group_index) {
                        let raw = (drag.start_scroll + delta * max_start.0 as f32 / travel)
                            .clamp(0.0, max_start.0 as f32)
                            as usize;
                        if raw == max_start.0 {
                            document.scroll_line = max_start.0;
                            document.scroll_seg = max_start.1;
                        } else {
                            let current = document.scroll_line;
                            document.scroll_line = if raw < current {
                                document.visible_line_backward(raw)
                            } else if raw > current {
                                document.visible_line_forward(raw)
                            } else {
                                raw
                            };
                            document.scroll_seg = 0;
                        }
                    }
                }
            }
            ScrollbarKind::EditorH(group_index) => {
                let info = self.groups.get(group_index).and_then(|group| {
                    group.document().map(|document| {
                        (
                            group.viewport.0,
                            self.gutter_width_for(group_index, document.buffer().line_count()),
                            document.shared().longest_cache.map(|(_, longest)| longest),
                        )
                    })
                });
                if let Some((vw, gutter, Some(longest))) = info {
                    let text_x0 = gutter + TEXT_PADDING;
                    let view_px = vw - text_x0;
                    // Same content definition as the thumb geometry.
                    let content_px = longest as f32 * self.advance();
                    if view_px > 0.0 && content_px > view_px {
                        let longest_px = text_x0 + longest as f32 * self.advance();
                        if let Some(document) = self.group_document_mut(group_index) {
                            let next = drag.start_scroll + delta * content_px / view_px;
                            document.scroll_x = fasditor_core::clamp_scroll_x(next, longest_px, vw);
                        }
                    }
                }
            }
        }
        self.wake_scrollbar(drag.kind, cx);
        cx.notify();
    }

    /// Window-space origin of the editor element: right of the sidebar and
    /// its divider, below the tab strip. The layout is ours, so the origin
    /// is known exactly without storing paint bounds.
    /// Whether a group's tab strip row is drawn: only groups with
    /// tabs. With no tab open there is no strip and no tab-bar icons
    /// (owner ruling). Render and every hit-test must agree on this.
    fn strip_shown(&self, group_index: usize) -> bool {
        !self.groups[group_index].tabs.is_empty()
    }

    fn editor_origin(&self) -> (f32, f32) {
        // Column widths come from each group's last painted size (flex
        // weights distribute the rest), so origins accumulate them.
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width + 5.0
        } else {
            0.0
        };
        let x = sidebar_w
            + self.groups[..self.active_group]
                .iter()
                .map(|group| group.viewport.0)
                .sum::<f32>();
        let y = TITLE_BAR_HEIGHT
            + if self.strip_shown(self.active_group) {
                TAB_STRIP_HEIGHT
            } else {
                0.0
            };
        (x, y)
    }

    /// Whether a window-space point is over any group's gutter. Used only
    /// to trigger repaints when hover state flips (chevrons paint from the
    /// live mouse position in the element pass).
    fn gutter_hover_at(&self, position: gpui::Point<gpui::Pixels>) -> bool {
        if self.viewport.0 <= 0.0 {
            return false;
        }
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width + 5.0
        } else {
            0.0
        };
        let x = f32::from(position.x);
        let y = f32::from(position.y);
        if x < sidebar_w {
            return false;
        }
        let mut col_x = sidebar_w;
        for (index, group) in self.groups.iter().enumerate() {
            let origin_y = TITLE_BAR_HEIGHT
                + if self.strip_shown(index) {
                    TAB_STRIP_HEIGHT
                } else {
                    0.0
                };
            let line_count = group.document().map_or(1, |d| d.buffer().line_count());
            if x >= col_x
                && x < col_x + group.viewport.0
                && y >= origin_y
                && y < origin_y + group.viewport.1
            {
                return x < col_x + self.gutter_width_for(index, line_count);
            }
            col_x += group.viewport.0;
        }
        false
    }

    /// Focus the group under a window-space point (editor columns area
    /// only), syncing the viewport mirror. Used by mouse press and wheel.
    fn focus_group_at(&mut self, x: f32, y: f32) {
        if y < TITLE_BAR_HEIGHT || self.viewport.0 <= 0.0 {
            return;
        }
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width + 5.0
        } else {
            0.0
        };
        if x < sidebar_w {
            return;
        }
        let mut col_x = sidebar_w;
        for (index, group) in self.groups.iter().enumerate() {
            if x < col_x + group.viewport.0 || index == self.groups.len() - 1 {
                self.switch_group(index);
                return;
            }
            col_x += group.viewport.0;
        }
    }

    /// Char index at a window-space point, clamped into the buffer. Mirrors
    /// the paint geometry: gutter + padding, then monospace columns.
    fn point_to_char(&self, point: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let document = self.document()?;
        if self.settings.word_wrap {
            let (origin_x, origin_y) = self.editor_origin();
            let rel_y = (f32::from(point.y) - origin_y).max(0.0);
            let rel_row = (rel_y / self.line_height()) as usize;
            let from = self.clamped_scroll(document);
            let (line, seg) = self.step_visual(document, from.0, from.1, rel_row as isize);
            let segments = self.line_segments(document, line);
            let range = &segments[seg];
            let text_x0 = self.gutter_width(document.buffer().line_count()) + TEXT_PADDING;
            let rel_x = f32::from(point.x) - origin_x - text_x0;
            let col = if rel_x <= 0.0 {
                0
            } else {
                (rel_x / self.advance() + 0.5) as usize
            };
            return Some(self.char_at_visual_col(document, line, range, col));
        }
        let (origin_x, origin_y) = self.editor_origin();
        let rel_y = (f32::from(point.y) - origin_y).max(0.0);
        let row = (document.scroll_line + (rel_y / self.line_height()) as usize)
            .min(document.buffer().line_count().saturating_sub(1));
        let bounds = document.buffer().line_content_bounds(row);
        let text_x0 = self.gutter_width(document.buffer().line_count()) + TEXT_PADDING;
        let rel_x = f32::from(point.x) - origin_x - text_x0 + document.scroll_x;
        let col = if rel_x <= 0.0 {
            0
        } else {
            (rel_x / self.advance() + 0.5) as usize
        };
        Some(bounds.start + col.min(bounds.end - bounds.start))
    }

    /// Word range around `index` within its line (word chars are
    /// alphanumeric or '_'). Empty when the click lands on whitespace.
    fn word_range_at(document: &Document, index: usize) -> Range<usize> {
        let line = document.buffer().line_of(index);
        let bounds = document.buffer().line_content_bounds(line);
        let chars: Vec<char> = document.buffer().slice(bounds.clone()).chars().collect();
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut lo = (index - bounds.start).min(chars.len());
        let mut hi = lo;
        while lo > 0 && is_word(chars[lo - 1]) {
            lo -= 1;
        }
        while hi < chars.len() && is_word(chars[hi]) {
            hi += 1;
        }
        bounds.start + lo..bounds.start + hi
    }

    /// The visible line under a window-space point (for gutter clicks),
    /// following the same visual-row walk as `point_to_char`.
    fn visible_line_at(&self, point: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let document = self.document()?;
        let (_origin_x, origin_y) = self.editor_origin();
        let rel_y = (f32::from(point.y) - origin_y).max(0.0);
        let rel_row = (rel_y / self.line_height()) as usize;
        if self.settings.word_wrap {
            let from = self.clamped_scroll(document);
            Some(
                self.step_visual(document, from.0, from.1, rel_row as isize)
                    .0,
            )
        } else {
            let last = document.buffer().line_count().saturating_sub(1);
            let mut line = document.visible_line_forward(document.scroll_line);
            for _ in 0..rel_row {
                if line >= last {
                    break;
                }
                line = document.visible_line_forward(line + 1);
            }
            Some(line)
        }
    }

    /// Mouse press in the editor area: place the caret (click), select a word
    /// (double-click), or select the line (triple-click). Presses on the
    /// sidebar/tab strip never reach here (region guard) and keep their own
    /// handlers.
    fn mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != gpui::MouseButton::Left {
            return;
        }
        // Any press outside the open menu (title-bar titles stop propagation
        // themselves) closes it, then the press acts normally.
        if self.open_menu.is_some() {
            self.open_menu = None;
            self.appearance_open = false;
            cx.notify();
        }
        // Clicking in the editor while the prompt is open hands focus to
        // the editor (the prompt stays open; Esc or Ctrl+F returns to
        // it). The prompt's own controls stop propagation before here.
        if self.prompt_active_input {
            self.prompt_active_input = false;
        }
        // Pressing another column focuses its group before anything else.
        self.focus_group_at(f32::from(event.position.x), f32::from(event.position.y));
        // A press on a scrollbar strip starts a thumb drag instead of
        // placing the caret (the sidebar thumb stops propagation
        // itself; this covers the painted editor bars).
        if let Some(kind) = self.scrollbar_hover_at(event.position) {
            self.begin_scrollbar_drag(kind, event.position, cx);
            return;
        }
        let (origin_x, origin_y) = self.editor_origin();
        let rel_x = f32::from(event.position.x) - origin_x;
        let rel_y = f32::from(event.position.y) - origin_y;
        // Outside the editor element (prompt bar zone, window edges): ignore.
        if rel_x < 0.0 || rel_y < 0.0 || rel_x > self.viewport.0 || rel_y > self.viewport.1 {
            return;
        }
        window.focus(&self.focus_handle, cx);
        // A press on a fold chevron in the gutter toggles the fold instead
        // of placing the caret.
        let fold_line = self.document().and_then(|document| {
            let gutter = self.gutter_width(document.buffer().line_count());
            (rel_x < gutter && (gutter - 20.0..gutter - 4.0).contains(&rel_x))
                .then(|| self.visible_line_at(event.position))
                .flatten()
                .filter(|line| document.fold_end_at(*line).is_some())
        });
        if let Some(line) = fold_line {
            self.toggle_fold_at(line, cx);
            return;
        }
        let Some(index) = self.point_to_char(event.position) else {
            return;
        };
        let selection = match event.click_count {
            1 => Selection::caret(index),
            2 => {
                let range = self
                    .document()
                    .map(|document| Self::word_range_at(document, index))
                    .unwrap_or(index..index);
                Selection::new(range.start, range.end)
            }
            _ => {
                let range = self
                    .document()
                    .map(|document| {
                        let line = document.buffer().line_of(index);
                        document.buffer().line_content_bounds(line)
                    })
                    .unwrap_or(index..index);
                Selection::new(range.start, range.end)
            }
        };
        self.drag_anchor = if event.click_count == 1 {
            Some(index)
        } else {
            None
        };
        if let Some(document) = self.document_mut() {
            document.history_mut().break_coalescing();
            document.selection = selection;
        }
        self.scroll_caret_into_view();
        cx.notify();
    }

    /// Scroll the view while a drag pointer is beyond an editor edge, by the
    /// overshoot amount. Event-driven (mouse-move only): holding the pointer
    /// perfectly still past the edge will not keep scrolling — a later
    /// refinement can add a frame loop for that.
    fn auto_scroll_for_drag(&mut self, position: gpui::Point<gpui::Pixels>) {
        if self.viewport.0 <= 0.0 || self.viewport.1 <= 0.0 {
            return;
        }
        let (origin_x, origin_y) = self.editor_origin();
        let rel_x = f32::from(position.x) - origin_x;
        let rel_y = f32::from(position.y) - origin_y;
        let Some(text_x0) = self
            .document()
            .map(|d| self.gutter_width(d.buffer().line_count()) + TEXT_PADDING)
        else {
            return;
        };
        // GPUI clamps the pointer inside the window, so past-the-right/bottom
        // positions never exceed the viewport size: those edges need a zone
        // (last line / last few columns) instead of an overshoot test. The
        // top/left edges have real overshoot space (tab strip / gutter).
        let dline: isize = if rel_y < 0.0 {
            -(((-rel_y) / self.line_height()) as isize).max(1)
        } else if rel_y >= self.viewport.1 - self.line_height() {
            1 + ((rel_y - (self.viewport.1 - self.line_height())) / self.line_height()) as isize
        } else {
            0
        };
        let edge_step = self.advance() * 3.0;
        let dx = if rel_x >= self.viewport.0 - edge_step {
            (rel_x - (self.viewport.0 - edge_step)).max(edge_step)
        } else if rel_x < text_x0 {
            -(text_x0 - rel_x)
        } else {
            0.0
        };
        if dline == 0 && dx == 0.0 {
            return;
        }
        let wrap = self.settings.word_wrap;
        let max_chars = self.document().map_or(1, |document| {
            self.wrap_max_chars(document.buffer().line_count())
        });
        let max_line = self
            .document()
            .map_or(0, |document| document.max_scroll_start(wrap, max_chars).0);
        if let Some(document) = self.document_mut() {
            let dline = dline.clamp(-100, 100);
            if wrap {
                Self::scroll_visual_by(document, max_chars, dline);
            } else if dline < 0 {
                document.scroll_line = document.scroll_line.saturating_sub((-dline) as usize);
                document.scroll_x = (document.scroll_x + dx).max(0.0);
            } else if dline > 0 {
                document.scroll_line = (document.scroll_line + dline as usize).min(max_line);
                document.scroll_x = (document.scroll_x + dx).max(0.0);
            } else {
                document.scroll_x = (document.scroll_x + dx).max(0.0);
            }
        }
        // Keep the horizontal offset within the content (caret-aware clamp).
        if dx != 0.0
            && let Some((caret_col, longest, caret_line)) = self.caret_and_longest()
        {
            self.reclamp_horizontal(caret_line, caret_col, longest);
        }
    }

    /// Extend the selection while a mouse drag is in progress.
    fn mouse_drag(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        self.auto_scroll_for_drag(position);
        let Some(index) = self.point_to_char(position) else {
            return;
        };
        if let Some(document) = self.document_mut()
            && document.selection != Selection::new(anchor, index)
        {
            document.selection = Selection::new(anchor, index);
            cx.notify();
        }
    }
}

/// What the paint pass draws. Holds the document by reference so no buffer is copied.
pub enum EditorStateView<'a> {
    Hint,
    Error { error: &'a LoadError },
    Loading,
    Ready(EditorState, &'a Document),
}

impl Editor {
    /// Window title for the active tab: `• name - Fasditor` while modified.
    fn window_title(&self) -> String {
        match self.document() {
            Some(document) => {
                let marker = if document.history().is_modified() {
                    "• "
                } else {
                    ""
                };
                format!("{marker}{} - Fasditor", document.title_string())
            }
            None => "Fasditor".to_string(),
        }
    }

    fn tab_label(&self, tab: &Tab) -> (String, bool) {
        match &tab.state {
            TabState::Ready(document) => (document.title_string(), document.is_modified()),
            TabState::Loading => {
                let name = tab
                    .path
                    .as_deref()
                    .and_then(|path| path.file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("…")
                    .to_string();
                (name, false)
            }
            TabState::Error { path, .. } => {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("…")
                    .to_string();
                (name, false)
            }
        }
    }

    /// Total tab-strip width for scroll clamping: the painted sum of
    /// item widths recorded by the strip row's prepaint listener.
    /// The `chars × 7 px` estimate is only a fallback before the
    /// first frame paints (it overestimates, which let tabs scroll
    /// past the content end leaving a gap before the icon holder).
    fn tab_strip_total_width(&self, group_index: usize) -> f32 {
        let measured = self.groups[group_index].strip_width.get();
        if measured > 0.0 {
            return measured;
        }
        self.groups[group_index]
            .tabs
            .iter()
            .map(|tab| self.tab_label(tab).0.chars().count() as f32 * 7.0 + 54.0)
            .sum()
    }

    fn tab_strip_visible_width(&self, group_index: usize) -> f32 {
        // The last group's strip ends where the icon overlay begins.
        let reserved = if group_index + 1 == self.groups.len() && self.strip_shown(group_index) {
            TAB_HOLDER_WIDTH
        } else {
            0.0
        };
        (self.groups[group_index].viewport.0 - reserved).max(0.0)
    }

    fn tab_strip_max_scroll(&self, group_index: usize) -> f32 {
        (self.tab_strip_total_width(group_index) - self.tab_strip_visible_width(group_index))
            .max(0.0)
    }

    fn scroll_tabs(&mut self, group_index: usize, dx: f32, cx: &mut Context<Self>) {
        let next = (self.groups[group_index].tab_scroll_x + dx)
            .clamp(0.0, self.tab_strip_max_scroll(group_index));
        if next != self.groups[group_index].tab_scroll_x {
            self.groups[group_index].tab_scroll_x = next;
            cx.notify();
        }
    }

    /// The tab strip: one item per tab, active tab joined to the editor
    /// surface. Clicking activates. A modified tab shows a • that swaps to
    /// × on hover (VS Code style), so it stays closable by mouse. The row
    /// shifts left by the strip scroll offset (title-bar arrows/wheel).
    fn tab_strip(&self, group_index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let accent = crate::theme::to_rgba(self.theme.ui.accent);

        let group = &self.groups[group_index];
        let scroll = group
            .tab_scroll_x
            .min(self.tab_strip_max_scroll(group_index));
        let strip_width = group.strip_width.clone();
        let mut row = gpui::div()
            .on_children_prepainted(move |bounds, _window, _cx| {
                strip_width.set(bounds.iter().map(|bound| f32::from(bound.size.width)).sum());
            })
            .flex()
            .flex_none()
            .h_full()
            .relative()
            .left(gpui::px(-scroll));
        for (index, tab) in group.tabs.iter().enumerate() {
            let (title, modified) = self.tab_label(tab);
            let is_active = group_index == self.active_group && index == group.active;
            let mut item = gpui::div()
                .id(("tab", tab.id))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .h_full()
                .flex_none()
                .cursor_pointer()
                .bg(if is_active { editor_bg } else { panel })
                .text_size(gpui::px(12.0))
                .text_color(if is_active { accent } else { muted })
                .on_click(cx.listener(move |this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.activate_tab(group_index, index, cx);
                }))
                .child(gpui::SharedString::from(title));
            if modified {
                let hovered = self.hovered_close_tab == Some(tab.id);
                let tab_id = tab.id;
                item = item.child(
                    gpui::div()
                        .id(("tab-close", tab.id))
                        .flex()
                        .flex_none()
                        .w(gpui::px(14.0))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(if hovered { muted } else { accent })
                        .on_hover(cx.listener(move |this, hovered, _window, cx| {
                            if *hovered {
                                this.hovered_close_tab = Some(tab_id);
                            } else if this.hovered_close_tab == Some(tab_id) {
                                this.hovered_close_tab = None;
                            }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(group_index, index, window, cx);
                        }))
                        .child(if hovered {
                            gpui::svg()
                                .data(include_bytes!("../../../assets/icons/x.svg"))
                                .size(gpui::px(12.0))
                                .text_color(muted)
                                .into_any_element()
                        } else {
                            gpui::SharedString::from("•").into_any_element()
                        }),
                );
            } else {
                item = item.child(
                    gpui::div()
                        .id(("tab-close", tab.id))
                        .flex()
                        .flex_none()
                        .w(gpui::px(14.0))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(muted)
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(group_index, index, window, cx);
                        }))
                        .child(
                            gpui::svg()
                                .data(include_bytes!("../../../assets/icons/x.svg"))
                                .size(gpui::px(12.0))
                                .text_color(muted),
                        ),
                );
            }
            row = row.child(item);
        }
        gpui::div()
            .id(("tab-strip", group_index))
            .flex_none()
            .w_full()
            .h(gpui::px(TAB_STRIP_HEIGHT))
            .overflow_hidden()
            .bg(panel)
            .child(row)
    }

    /// The icon segment: [live server][terminal][split] overlaid at
    /// the workspace's top-right corner, level with the tab bars.
    /// It never divides with split view and never follows the
    /// active group (owner layout rule); the buttons still act on
    /// the active group/tab. Only the tab-bar row is overlaid —
    /// below it the editor columns own the full width to the
    /// window edge, so there is no empty holder column (painting
    /// the segment as a full-height column left an 88 px editor-
    /// coloured reserve that read as an empty minimap).
    fn tab_bar_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let dim = crate::theme::to_rgba(self.theme.ui.line_number);
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let live_icon: &[u8] = if self.live_server.is_some() {
            include_bytes!("../../../assets/icons/stop.svg")
        } else {
            include_bytes!("../../../assets/icons/play.svg")
        };
        let hovered_button = self.hovered_toolbar_button;
        let button = |id: &'static str,
                      icon: &'static [u8],
                      cx: &mut Context<Self>,
                      on_click: fn(&mut Editor, &mut Context<Self>)| {
            let is_hovered = hovered_button == Some(id);
            gpui::div()
                .id(id)
                .flex()
                .flex_none()
                .w(gpui::px(28.0))
                .h_full()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, hovered, _window, cx| {
                    let next = if *hovered {
                        Some(id)
                    } else if this.hovered_toolbar_button == Some(id) {
                        None
                    } else {
                        this.hovered_toolbar_button
                    };
                    if next != this.hovered_toolbar_button {
                        this.hovered_toolbar_button = next;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    on_click(this, cx);
                }))
                .child(
                    // The VS Code-style hover box hugs the glyph
                    // (22 px rounded), inside the larger hit area.
                    gpui::div()
                        .flex()
                        .flex_none()
                        .w(gpui::px(22.0))
                        .h(gpui::px(22.0))
                        .items_center()
                        .justify_center()
                        .rounded(gpui::px(4.0))
                        .bg(if is_hovered { hover_bg } else { panel })
                        .child(
                            gpui::svg()
                                .data(icon)
                                .size(gpui::px(16.0))
                                .text_color(if is_hovered { text } else { muted }),
                        ),
                )
        };
        let mut actions = gpui::div()
            .id("tab-bar-actions")
            .flex()
            .flex_none()
            .h_full()
            .items_center()
            .child(button("tab-live", live_icon, cx, |this, cx| {
                this.toggle_live_server(cx)
            }))
            .child(button(
                "tab-terminal",
                include_bytes!("../../../assets/icons/terminal.svg"),
                cx,
                |this, cx| this.open_terminal(cx),
            ));
        // Split Right: disabled (greyed, with tooltip) at 3 groups.
        let split_enabled = self.groups.len() < 3;
        let split_hovered = split_enabled && self.hovered_toolbar_button == Some("tab-split");
        let mut split = gpui::div()
            .id("tab-split")
            .flex()
            .flex_none()
            .w(gpui::px(28.0))
            .h_full()
            .items_center()
            .justify_center();
        if split_enabled {
            split = split
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered, _window, cx| {
                    let next = if *hovered {
                        Some("tab-split")
                    } else if this.hovered_toolbar_button == Some("tab-split") {
                        None
                    } else {
                        this.hovered_toolbar_button
                    };
                    if next != this.hovered_toolbar_button {
                        this.hovered_toolbar_button = next;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _event, _window, cx| {
                    this.split_right(cx);
                }));
        } else {
            let tip_bg = crate::theme::to_rgba(self.theme.ui.panel);
            let tip_fg = text;
            split = split.tooltip(move |_window, cx| {
                cx.new(|_| TextTooltip {
                    text: "Maximum 3 columns".into(),
                    bg: tip_bg,
                    fg: tip_fg,
                })
                .into()
            });
        }
        actions = actions.child(
            split.child(
                gpui::div()
                    .flex()
                    .flex_none()
                    .w(gpui::px(22.0))
                    .h(gpui::px(22.0))
                    .items_center()
                    .justify_center()
                    .rounded(gpui::px(4.0))
                    .bg(if split_hovered { hover_bg } else { panel })
                    .child(
                        gpui::svg()
                            .data(include_bytes!("../../../assets/icons/split.svg"))
                            .size(gpui::px(16.0))
                            .text_color(if split_hovered {
                                text
                            } else if split_enabled {
                                muted
                            } else {
                                dim
                            }),
                    ),
            ),
        );
        // Overlay segment at the workspace's top-right corner (see
        // the fn doc): only the tab-bar row is covered; the editor
        // columns below use the full width to the window edge.
        gpui::div()
            .id("tab-bar-holder")
            .absolute()
            .top_0()
            .right_0()
            .w(gpui::px(TAB_HOLDER_WIDTH))
            .h(gpui::px(TAB_STRIP_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .bg(panel)
            .child(actions)
    }

    /// Tree rows that fit the sidebar list: from its measured
    /// laid-out height (24 px rows), falling back to the editor
    /// viewport estimate before the first paint records it. Every
    /// sidebar scroll consumer (render window, wheel clamp, thumb
    /// geometry, drag, hover hit-test) shares this count so they
    /// cannot disagree by a row — the old `(viewport.1 − 30) / 24`
    /// estimate bottomed the thumb with rows still clipped below.
    fn sidebar_visible_rows(&self) -> usize {
        ((self.sidebar_track_height() / 24.0) as usize).max(1)
    }

    /// Height of the sidebar list in px: the height its prepaint pass
    /// recorded, falling back to the editor viewport estimate before the
    /// first paint. The list sits under the 30 px header.
    fn sidebar_track_height(&self) -> f32 {
        let measured = self.sidebar_list_height.get();
        if measured > 0.0 {
            measured
        } else {
            (self.window_size.1 - TITLE_BAR_HEIGHT - 30.0).max(0.0)
        }
    }

    /// The sidebar: header (project name, collapse-all button) over the lazy
    /// file tree. Only the visible window of rows renders; the wheel over
    /// the sidebar scrolls by whole rows.
    fn sidebar_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // An open dropdown/context menu paints over the sidebar, but
        // GPUI still hit-tests (and fires on_hover on) the rows and
        // header buttons beneath it — their hover highlight showed
        // through beside the card. Suppress sidebar hover paint
        // while a menu overlays the sidebar.
        let overlay_open = self.open_menu.is_some() || self.context_menu.is_some();
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let selected_bg = crate::theme::to_rgba(self.theme.ui.selected);
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        let tree_guide = crate::theme::to_rgba(self.theme.ui.line_number);
        let warning = crate::theme::to_rgba(self.theme.ui.warning);
        let success = crate::theme::to_rgba(self.theme.ui.success);

        let header_title = self
            .project_root
            .as_deref()
            .and_then(|root| root.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("EXPLORER")
            .to_string();
        let mut sidebar = gpui::div()
            .id("sidebar")
            .flex()
            .flex_col()
            .flex_none()
            .w(gpui::px(self.sidebar_width))
            .h_full()
            .overflow_hidden()
            .relative()
            .on_hover(cx.listener(|this, hovered, _window, cx| {
                if *hovered {
                    this.refresh_external_changes(cx);
                }
            }))
            .bg(panel)
            .child(
                gpui::div()
                    .flex_none()
                    .h(gpui::px(30.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .text_size(gpui::px(12.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(text)
                    .child(gpui::SharedString::from(header_title))
                    .child({
                        let mut buttons = gpui::div().flex().items_center().gap_1().flex_none();
                        if self.project_root.is_some() {
                            // Same VS Code-style hover box as the tab-bar
                            // holder buttons (shared hover state).
                            let icon_button = |id: &'static str,
                                               icon: &'static [u8],
                                               cx: &mut Context<Self>,
                                               on_click: fn(
                                &mut Editor,
                                &mut Window,
                                &mut Context<Self>,
                            )| {
                                let is_hovered =
                                    !overlay_open && self.hovered_toolbar_button == Some(id);
                                gpui::div()
                                    .id(id)
                                    .flex()
                                    .flex_none()
                                    .w(gpui::px(22.0))
                                    .h(gpui::px(22.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .rounded(gpui::px(4.0))
                                    .bg(if is_hovered { hover_bg } else { panel })
                                    .on_hover(cx.listener(move |this, hovered, _window, cx| {
                                        let next = if *hovered {
                                            Some(id)
                                        } else if this.hovered_toolbar_button == Some(id) {
                                            None
                                        } else {
                                            this.hovered_toolbar_button
                                        };
                                        if next != this.hovered_toolbar_button {
                                            this.hovered_toolbar_button = next;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _event, window, cx| {
                                        on_click(this, window, cx);
                                    }))
                                    .child(
                                        gpui::svg()
                                            .data(icon)
                                            .size(gpui::px(16.0))
                                            .text_color(if is_hovered { text } else { muted }),
                                    )
                            };
                            buttons = buttons
                                .child(icon_button(
                                    "sidebar-new-file",
                                    include_bytes!("../../../assets/icons/file-plus.svg"),
                                    cx,
                                    |this, window, cx| this.open_new_file(window, cx),
                                ))
                                .child(icon_button(
                                    "sidebar-new-folder",
                                    include_bytes!("../../../assets/icons/folder-plus.svg"),
                                    cx,
                                    |this, window, cx| this.open_new_folder(window, cx),
                                ))
                                .child(icon_button(
                                    "collapse-all",
                                    include_bytes!("../../../assets/icons/collapse-all.svg"),
                                    cx,
                                    |this, window, cx| {
                                        window.focus(&this.focus_handle, cx);
                                        this.collapse_all_folders(cx);
                                    },
                                ));
                        }
                        buttons
                    }),
            );

        if self.project_root.is_none() {
            sidebar = sidebar.child(
                gpui::div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(gpui::px(12.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from("NO FOLDER OPENED")),
            );
            return sidebar;
        }
        if !self.tree_loaded {
            sidebar = sidebar.child(
                gpui::div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(gpui::px(12.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from("Loading…")),
            );
            return sidebar;
        }

        let mut rows: Vec<(&TreeNode, usize)> = Vec::new();
        collect_visible(&self.tree_roots, 0, &mut rows);
        // Rows are 24 px under the 30 px header; render only the window.
        let visible = self.sidebar_visible_rows();
        let offset = self
            .tree_scroll_line
            .min(rows.len().saturating_sub(visible));
        let total_rows = rows.len();
        let visible_rows = visible;
        let row_offset = offset;
        let mut list = gpui::div().flex().flex_col().flex_1().min_w(gpui::px(0.0));
        for (index, (node, depth)) in rows.into_iter().enumerate().skip(offset).take(visible) {
            let is_selected = self.selected_path.as_deref() == Some(node.path.as_path());
            let path = node.path.clone();
            let menu_path = path.clone();
            let hover_path = path.clone();
            let is_dir = node.is_dir;
            let is_hovered =
                !overlay_open && self.hovered_tree_path.as_deref() == Some(node.path.as_path());
            let mut row = gpui::div()
                .id(("tree-row", index))
                .relative()
                .flex()
                .items_center()
                .flex_none()
                .w_full()
                .overflow_hidden()
                .h(gpui::px(24.0))
                .pl(gpui::px(12.0 + depth as f32 * 14.0))
                .pr_2()
                .cursor_pointer()
                .bg(if is_selected {
                    selected_bg
                } else if is_hovered {
                    hover_bg
                } else {
                    panel
                })
                .text_size(gpui::px(12.0))
                .text_color(text)
                .on_hover(cx.listener(move |this, hovered, _window, cx| {
                    let next = if *hovered {
                        Some(hover_path.clone())
                    } else if this.hovered_tree_path.as_ref() == Some(&hover_path) {
                        None
                    } else {
                        this.hovered_tree_path.clone()
                    };
                    if next != this.hovered_tree_path {
                        this.hovered_tree_path = next;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_context_menu(
                            menu_path.clone(),
                            is_dir,
                            event.position,
                            window,
                            cx,
                        );
                    }),
                )
                .on_click(cx.listener(move |this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.click_node(path.clone(), is_dir, cx);
                }));
            for level in 0..depth {
                row = row.child(
                    gpui::div()
                        .absolute()
                        .left(gpui::px(12.0 + level as f32 * 14.0 + 7.0))
                        .top(gpui::px(0.0))
                        .w(gpui::px(1.0))
                        .h(gpui::px(24.0))
                        .bg(tree_guide),
                );
            }
            let mut row = row
                .child(
                    gpui::div()
                        .flex()
                        .flex_none()
                        .w(gpui::px(14.0))
                        .h_full()
                        .items_center()
                        .justify_center()
                        .mr(gpui::px(5.0))
                        .child(if is_dir {
                            gpui::svg()
                                .data(if node.expanded {
                                    include_bytes!("../../../assets/icons/chevron-down.svg")
                                        as &[u8]
                                } else {
                                    include_bytes!("../../../assets/icons/chevron-right.svg")
                                        as &[u8]
                                })
                                .size(gpui::px(14.0))
                                .text_color(tree_guide)
                                .into_any_element()
                        } else {
                            let kind = file_icon(&node.name);
                            gpui::svg()
                                .data(file_icon_asset(kind))
                                .size(gpui::px(14.0))
                                .text_color(file_icon_color(kind, &self.theme))
                                .into_any_element()
                        }),
                )
                // The name gets the row's remaining width and clips at
                // the edge instead of painting over the editor: GPUI
                // text does not shrink to fit its parent by itself.
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w(gpui::px(0.0))
                        .truncate()
                        .child(gpui::SharedString::from(node.name.clone())),
                );
            if let Some(change) = self.git.index.status(&node.path) {
                let color = match change {
                    GitChange::Modified => warning,
                    GitChange::Untracked => success,
                };
                let badge = if is_dir {
                    gpui::div()
                        .w(gpui::px(6.0))
                        .h(gpui::px(6.0))
                        .rounded(gpui::px(3.0))
                        .bg(color)
                        .into_any_element()
                } else {
                    let icon = match change {
                        GitChange::Modified => {
                            include_bytes!("../../../assets/icons/letter-m.svg") as &[u8]
                        }
                        GitChange::Untracked => {
                            include_bytes!("../../../assets/icons/letter-u.svg") as &[u8]
                        }
                    };
                    gpui::svg()
                        .data(icon)
                        .size(gpui::px(11.0))
                        .text_color(color)
                        .into_any_element()
                };
                row = row.child(
                    gpui::div()
                        .flex()
                        .flex_none()
                        .w(gpui::px(14.0))
                        .h_full()
                        .items_center()
                        .justify_center()
                        .child(badge),
                );
            }
            list = list.child(row);
        }
        // Body row: the row list with, only when the tree overflows, the
        // 12 px scrollbar strip overlaid at the right edge. Overlaying
        // rather than taking a flex column keeps row hover/selection
        // bands running to the sidebar's edge (the strip reserves no
        // panel-coloured gap); the thumb is painted by a canvas from its
        // own exact bounds — never from estimated heights — so it cannot
        // spill below the sidebar into the status bar. The first child's
        // (the list's) painted height is recorded for sidebar_visible_rows.
        let list_height = self.sidebar_list_height.clone();
        let mut body = gpui::div()
            .on_children_prepainted(move |bounds, _window, _cx| {
                if let Some(first) = bounds.first() {
                    list_height.set(f32::from(first.size.height));
                }
            })
            .relative()
            .flex()
            .flex_1()
            .min_h(gpui::px(0.0))
            .child(list);
        if total_rows > visible_rows {
            let hovered = self.scrollbar_hover == Some(ScrollbarKind::Sidebar);
            let show = self.sidebar_scrollbar_visible || hovered;
            let alpha = if hovered { 0.7 } else { 0.45 };
            let color = muted.alpha(alpha);
            let thumb_canvas = gpui::canvas(
                move |_bounds, _window, _cx| {},
                move |bounds, _state, window, _cx| {
                    if !show {
                        return;
                    }
                    let track_h = f32::from(bounds.size.height);
                    if track_h <= 0.0 {
                        return;
                    }
                    let thumb_len = (track_h * visible_rows as f32 / total_rows as f32)
                        .clamp(SCROLLBAR_MIN_THUMB, track_h);
                    let max_offset = (total_rows - visible_rows) as f32;
                    let off =
                        (track_h - thumb_len) * (row_offset as f32 / max_offset).clamp(0.0, 1.0);
                    let thumb = gpui::Bounds::new(
                        gpui::point(
                            bounds.left() + gpui::px((SCROLLBAR_HIT - SCROLLBAR_THICKNESS) / 2.0),
                            bounds.top() + gpui::px(off),
                        ),
                        gpui::size(gpui::px(SCROLLBAR_THICKNESS), gpui::px(thumb_len)),
                    );
                    let mut quad = gpui::fill(thumb, color);
                    quad.corner_radii = gpui::Corners::all(gpui::px(3.0));
                    window.paint_quad(quad);
                },
            )
            .size_full();
            body = body.child(
                gpui::div()
                    .id("sidebar-scrollbar")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(gpui::px(SCROLLBAR_HIT))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.begin_scrollbar_drag(ScrollbarKind::Sidebar, event.position, cx);
                        }),
                    )
                    .on_click(cx.listener(|_this, _event, _window, cx| {
                        cx.stop_propagation();
                    }))
                    .child(thumb_canvas),
            );
        }
        sidebar.child(body)
    }

    /// The 5 px drag handle at the sidebar's right edge (takes no layout
    /// space beyond its own width). Double-click resets to the default.
    fn divider_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // 5px grab area on the sidebar's right edge: it shares the
        // sidebar's panel colour, so the sidebar and editor meet with no
        // gap on the editor side, and hovering highlights the whole handle.
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let hover = crate::theme::to_rgba(self.theme.ui.hover);
        gpui::div()
            .id("sidebar-divider")
            .flex_none()
            .w(gpui::px(5.0))
            .h_full()
            .bg(panel)
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .hover(|style| style.bg(hover))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        this.sidebar_width = 240.0;
                        this.divider_dragging = false;
                        this.save_settings_now();
                    } else {
                        this.divider_dragging = true;
                    }
                    cx.notify();
                }),
            )
    }

    fn divider_move(&mut self, x: f32, cx: &mut Context<Self>) {
        if !self.divider_dragging {
            return;
        }
        let max = (self.window_size.0 / 2.0).clamp(160.0, 600.0);
        self.sidebar_width = x.clamp(160.0, max);
        cx.notify();
    }

    /// The divider between two groups: drag to resize the pair (their
    /// combined flex weight is preserved), double-click resets all
    /// columns to equal widths.
    fn group_divider_view(&self, left: usize, cx: &mut Context<Self>) -> impl IntoElement {
        // Same hairline-in-grab-area treatment as the sidebar divider.
        // When both neighbouring groups show tab strips, the top row
        // fills with panel colour so the two strips meet across it.
        let line = crate::theme::to_rgba(self.theme.ui.border);
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let hover = crate::theme::to_rgba(self.theme.ui.hover);
        let group_name: gpui::SharedString = format!("group-divider-{left}").into();
        let cap_group = group_name.clone();
        let strip_cap = (self.strip_shown(left) && self.strip_shown(left + 1)).then(move || {
            gpui::div()
                .absolute()
                .left(gpui::px(0.0))
                .top(gpui::px(0.0))
                .w_full()
                .h(gpui::px(TAB_STRIP_HEIGHT))
                .bg(panel)
                .group_hover(cap_group, move |style| style.bg(hover))
        });
        gpui::div()
            .id(("group-divider", left))
            .group(group_name)
            .flex_none()
            .w(gpui::px(5.0))
            .h_full()
            .relative()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .hover(|style| style.bg(hover))
            .children(strip_cap)
            .child(
                gpui::div()
                    .absolute()
                    .left(gpui::px(2.0))
                    .top(gpui::px(0.0))
                    .w(gpui::px(1.0))
                    .h_full()
                    .bg(line),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        for group in &mut this.groups {
                            group.width_weight = 1.0;
                        }
                        this.group_drag = None;
                    } else if this.groups.get(left + 1).is_some() {
                        this.group_drag = Some(GroupDrag {
                            left,
                            start_x: f32::from(event.position.x),
                            left_px: this.groups[left].viewport.0,
                            pair_px: this.groups[left].viewport.0
                                + this.groups[left + 1].viewport.0,
                            pair_weight: this.groups[left].width_weight
                                + this.groups[left + 1].width_weight,
                        });
                    }
                    cx.notify();
                }),
            )
    }

    /// Apply an in-flight column-divider drag to the pair's flex weights.
    fn group_drag_move(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(drag) = &self.group_drag else {
            return;
        };
        if drag.pair_px <= 240.0 {
            return;
        }
        let (left, new_left_px, pair_weight) = (
            drag.left,
            (drag.left_px + (x - drag.start_x)).clamp(120.0, drag.pair_px - 120.0),
            drag.pair_weight,
        );
        let left_weight = pair_weight * (new_left_px / drag.pair_px);
        if let Some(pair) = self.groups.get_mut(left..left + 2) {
            pair[0].width_weight = left_weight;
            pair[1].width_weight = (pair_weight - left_weight).max(0.05);
        }
        cx.notify();
    }

    /// One prompt-bar text field: selection painted with the theme's selected
    /// colour, an empty selection gets a thin line caret on the active field.
    fn field_view(
        &self,
        cx: &mut Context<Self>,
        field: &FieldState,
        is_active: bool,
        avail_chars: usize,
        which: u8,
        label_text: &str,
    ) -> gpui::Div {
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let accent = crate::theme::to_rgba(self.theme.ui.accent);
        let cursor_bg = crate::theme::to_rgba(self.theme.ui.cursor);
        let selected_bg = crate::theme::to_rgba(self.theme.ui.selected);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);

        let span = |text: String, bg: Option<gpui::Rgba>, fg: gpui::Rgba| {
            let mut div = gpui::div()
                .flex_none()
                .text_size(gpui::px(13.0))
                .text_color(fg)
                .child(gpui::SharedString::from(text));
            if let Some(bg) = bg {
                div = div.bg(bg);
            }
            div
        };

        // Only the slice around the caret is rendered; the row itself
        // clips at its flex bounds, so long input can no longer widen
        // the prompt bar or paint over the buttons beside it.
        let chars = field.chars();
        let start = slice_start(field.view_start, field.caret, avail_chars, chars.len());
        let end = (start + avail_chars).min(chars.len());
        let slice: Vec<char> = chars[start..end].to_vec();
        let slice_text: String = slice.iter().collect();
        let caret_rel = field.caret.saturating_sub(start).min(slice.len());
        let sel = field.sel_range();
        let sel_start = sel.start.saturating_sub(start).min(slice.len());
        let sel_end = sel.end.saturating_sub(start).min(slice.len());
        let sel_rel = sel_start..sel_end;
        let text_of = |range: Range<usize>| -> String { slice[range].iter().collect() };

        let click_slice = slice_text.clone();
        let click_label = label_text.to_string();
        let view_start = start;
        let mut row = gpui::div()
            .flex()
            .items_center()
            .flex_1()
            .min_w(gpui::px(0.0))
            .overflow_hidden()
            .h(gpui::px(26.0))
            .px_2()
            .bg(editor_bg)
            .border_1()
            .border_color(if is_active { accent } else { border })
            // Clicking places the caret (hit-tested against a shaped copy
            // of the visible slice) and makes this field the active one.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.prompt_active_input = true;
                    window.focus(&this.prompt_handle, cx);
                    let run_for = |text: &str| gpui::TextRun {
                        len: text.len(),
                        font: gpui::font(crate::font::UI_FAMILY),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let label_width = f32::from(
                        window
                            .text_system()
                            .shape_line(
                                gpui::SharedString::from(click_label.clone()),
                                gpui::px(13.0),
                                &[run_for(&click_label)],
                                None,
                            )
                            .width,
                    );
                    // Bar padding 12 + label + gap 8 + border 1 + field px_2 8.
                    let text_x = 12.0 + label_width + 8.0 + 1.0 + 8.0;
                    let rel = (f32::from(event.position.x) - text_x).max(0.0);
                    let line = window.text_system().shape_line(
                        gpui::SharedString::from(click_slice.clone()),
                        gpui::px(13.0),
                        &[run_for(&click_slice)],
                        None,
                    );
                    let byte_idx = line.closest_index_for_x(gpui::px(rel));
                    let char_idx = view_start + click_slice[..byte_idx].chars().count();
                    if let Some(prompt) = &mut this.prompt {
                        let target = match which {
                            0 => &mut prompt.input,
                            1 => &mut prompt.find,
                            _ => &mut prompt.replace,
                        };
                        target.caret = char_idx.min(target.text.chars().count());
                        target.anchor = target.caret;
                        if which == 1 {
                            prompt.active = PromptFieldKind::Search;
                        } else if which == 2 {
                            prompt.active = PromptFieldKind::Replace;
                        }
                    }
                    this.ensure_prompt_visible(window);
                    cx.notify();
                }),
            );
        if !sel_rel.is_empty() {
            row = row.child(span(text_of(0..sel_rel.start), None, text_color));
            row = row.child(span(
                text_of(sel_rel.clone()),
                Some(selected_bg),
                text_color,
            ));
            row = row.child(span(text_of(sel_rel.end..slice.len()), None, text_color));
        } else if is_active {
            row = row.child(span(text_of(0..caret_rel), None, text_color));
            // Thin line caret like the editor's, not a block.
            row = row.child(
                gpui::div()
                    .flex_none()
                    .w(gpui::px(2.0))
                    .h(gpui::px(16.0))
                    .bg(cursor_bg),
            );
            row = row.child(span(text_of(caret_rel..slice.len()), None, text_color));
        } else {
            row = row.child(span(text_of(0..slice.len()), None, text_color));
        }
        row
    }

    fn prompt_toggle_button(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        label: &str,
        is_on: bool,
        which: u8,
    ) -> impl IntoElement {
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let accent = crate::theme::to_rgba(self.theme.ui.accent);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        gpui::div()
            .id(id)
            .flex_none()
            .w(gpui::px(28.0))
            .h(gpui::px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .bg(if is_on { accent } else { editor_bg })
            .text_size(gpui::px(12.0))
            .text_color(if is_on { editor_bg } else { muted })
            .on_click(cx.listener(move |this, _event, window, cx| {
                window.focus(&this.prompt_handle, cx);
                this.prompt_active_input = true;
                if let Some(prompt) = &mut this.prompt {
                    match which {
                        0 => prompt.match_case = !prompt.match_case,
                        1 => prompt.regex = !prompt.regex,
                        _ => prompt.whole_word = !prompt.whole_word,
                    }
                }
                cx.notify();
            }))
            .child(gpui::SharedString::from(label.to_string()))
    }

    fn prompt_icon_button(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        content: impl IntoElement,
        on_click: impl Fn(&mut Editor, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        gpui::div()
            .id(id)
            .flex_none()
            .w(gpui::px(28.0))
            .h(gpui::px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(gpui::px(12.0))
            .text_color(muted)
            .on_click(cx.listener(move |this, _event, window, cx| on_click(this, window, cx)))
            .child(content)
    }

    fn prompt_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(prompt) = &self.prompt else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);
        let label = |text: &str| {
            gpui::div()
                .flex_none()
                .text_size(gpui::px(13.0))
                .text_color(text_color)
                .child(gpui::SharedString::from(text.to_string()))
        };
        let (input_avail, find_avail, replace_avail) = self.prompt_avails(window);

        let mut bar = gpui::div()
            .id("prompt-bar")
            .track_focus(&self.prompt_handle)
            .flex_none()
            .w_full()
            .bg(panel)
            .border_t_1()
            .border_color(border)
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|this, event, window, cx| {
                if this.prompt_key_down(event, window, cx) {
                    cx.stop_propagation();
                }
            }));

        match prompt.kind {
            PromptKind::Input => {
                let caption = input_caption(prompt.action.as_ref());
                let mut row = gpui::div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(label(caption))
                    .child(self.field_view(
                        cx,
                        &prompt.input,
                        self.prompt_active_input,
                        input_avail,
                        0,
                        caption,
                    ));
                row = row.child(
                    self.prompt_icon_button(
                        cx,
                        "prompt-close",
                        gpui::svg()
                            .data(include_bytes!("../../../assets/icons/x.svg"))
                            .size(gpui::px(14.0))
                            .text_color(muted),
                        |this, window, cx| {
                            this.close_prompt(window, cx);
                        },
                    ),
                );
                bar = bar.child(row);
            }
            PromptKind::Find | PromptKind::Replace => {
                // Find/Replace layout: toggles + count/error on the
                // left, and ONE shared right block holding both rows
                // (label + stretching field + buttons per row), so
                // the fields always have the same width and left
                // edge whatever the left side contains. All four
                // action buttons share one 84 px text-button style;
                // the Replace row's trailing spacer sits under the
                // Find row's × column.
                let text_button = |cx: &mut Context<Self>,
                                   id: &'static str,
                                   text: &str,
                                   on_click: fn(
                    &mut Editor,
                    &mut Window,
                    &mut Context<Self>,
                )| {
                    let border = crate::theme::to_rgba(self.theme.ui.border);
                    let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
                    gpui::div()
                        .id(id)
                        .flex_none()
                        .h(gpui::px(24.0))
                        .w(gpui::px(84.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(border)
                        .bg(editor_bg)
                        .cursor_pointer()
                        .text_size(gpui::px(12.0))
                        .text_color(text_color)
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            on_click(this, window, cx);
                        }))
                        .child(gpui::SharedString::from(text.to_string()))
                };
                let count_text = match &prompt.search_error {
                    Some(error) => gpui::div()
                        .flex_none()
                        .text_size(gpui::px(12.0))
                        .text_color(error_color)
                        .child(gpui::SharedString::from(error.clone()))
                        .into_any_element(),
                    None if prompt.matches.is_empty() => gpui::div()
                        .flex_none()
                        .text_size(gpui::px(12.0))
                        .text_color(muted)
                        .child(gpui::SharedString::from("No results"))
                        .into_any_element(),
                    None => gpui::div()
                        .flex_none()
                        .text_size(gpui::px(12.0))
                        .text_color(muted)
                        .child(gpui::SharedString::from(format!(
                            "{} of {}",
                            prompt.current_match.map(|c| c + 1).unwrap_or(0),
                            prompt.matches.len()
                        )))
                        .into_any_element(),
                };
                let find_row =
                    gpui::div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(
                            gpui::div()
                                .flex()
                                .flex_none()
                                .w(gpui::px(68.0))
                                .justify_end()
                                .child(label("Find:")),
                        )
                        .child(gpui::div().flex().flex_1().min_w(gpui::px(0.0)).child(
                            self.field_view(
                                cx,
                                &prompt.find,
                                self.prompt_active_input
                                    && prompt.active == PromptFieldKind::Search,
                                find_avail,
                                1,
                                "Find:",
                            ),
                        ))
                        .child(text_button(
                            cx,
                            "prompt-prev",
                            "Prev",
                            |this, window, cx| {
                                window.focus(&this.prompt_handle, cx);
                                this.prompt_active_input = true;
                                this.find_nav(false, cx);
                            },
                        ))
                        .child(text_button(
                            cx,
                            "prompt-next",
                            "Next",
                            |this, window, cx| {
                                window.focus(&this.prompt_handle, cx);
                                this.prompt_active_input = true;
                                this.find_nav(true, cx);
                            },
                        ))
                        .child(
                            self.prompt_icon_button(
                                cx,
                                "prompt-close",
                                gpui::svg()
                                    .data(include_bytes!("../../../assets/icons/x.svg"))
                                    .size(gpui::px(14.0))
                                    .text_color(muted),
                                |this, window, cx| {
                                    this.close_prompt(window, cx);
                                },
                            ),
                        );
                let mut right_block = gpui::div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_w(gpui::px(0.0))
                    .child(find_row);

                if prompt.kind == PromptKind::Replace {
                    let replace_row = gpui::div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(
                            gpui::div()
                                .flex()
                                .flex_none()
                                .w(gpui::px(68.0))
                                .justify_end()
                                .child(label("Replace:")),
                        )
                        .child(gpui::div().flex().flex_1().min_w(gpui::px(0.0)).child(
                            self.field_view(
                                cx,
                                &prompt.replace,
                                self.prompt_active_input
                                    && prompt.active == PromptFieldKind::Replace,
                                replace_avail,
                                2,
                                "Replace:",
                            ),
                        ))
                        .child(text_button(
                            cx,
                            "prompt-replace-one",
                            "Replace",
                            |this, window, cx| {
                                window.focus(&this.prompt_handle, cx);
                                this.prompt_active_input = true;
                                this.replace_current(cx);
                            },
                        ))
                        .child(text_button(
                            cx,
                            "prompt-replace-all",
                            "Replace All",
                            |this, window, cx| {
                                window.focus(&this.prompt_handle, cx);
                                this.prompt_active_input = true;
                                this.replace_all_matches(cx);
                            },
                        ))
                        // Empty counterpart of the Find row's × column,
                        // keeping both fields' left edges aligned.
                        .child(gpui::div().flex_none().w(gpui::px(28.0)));
                    right_block = right_block.child(replace_row);
                }
                let row = gpui::div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .w_full()
                    .child(self.prompt_toggle_button(
                        cx,
                        "prompt-toggle-case",
                        "Aa",
                        prompt.match_case,
                        0,
                    ))
                    .child(self.prompt_toggle_button(
                        cx,
                        "prompt-toggle-regex",
                        ".*",
                        prompt.regex,
                        1,
                    ))
                    .child(self.prompt_toggle_button(
                        cx,
                        "prompt-toggle-word",
                        "ab",
                        prompt.whole_word,
                        2,
                    ))
                    .child(gpui::div().mt(gpui::px(4.0)).child(count_text))
                    .child(right_block);
                bar = bar.child(row);
            }
        }
        bar.into_any_element()
    }

    /// The custom title bar: app icon, the five menus, a drag region,
    /// tab-strip arrows, the split icon (M4) and the window buttons.
    /// Menus/icons/buttons are outside the drag area; double-clicking the
    /// drag area toggles maximize (platform behavior for drag areas).
    fn title_bar_view(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chrome = crate::theme::to_rgba(self.theme.ui.chrome);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);

        let menu_pill_bounds = self.menu_pill_bounds.clone();
        let mut bar = gpui::div()
            .id("title-bar")
            .flex()
            .flex_none()
            .w_full()
            .h(gpui::px(TITLE_BAR_HEIGHT))
            .items_center()
            .bg(chrome)
            .child(
                gpui::div()
                    .id("title-logo")
                    .flex()
                    .flex_none()
                    .w(gpui::px(34.0))
                    .h_full()
                    .items_center()
                    .justify_center()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .child(
                        gpui::img("logo.png")
                            .w(gpui::px(18.0))
                            .h(gpui::px(18.0))
                            .object_fit(gpui::ObjectFit::Contain),
                    ),
            );

        for (index, kind) in MenuKind::ALL.iter().enumerate() {
            let kind = *kind;
            let is_open = self.open_menu == Some(kind);
            // VS Code-style: the label sits in a rounded pill that
            // highlights on hover and while its menu is open.
            let mut pill = gpui::div()
                .flex_none()
                .px_2()
                .py(gpui::px(2.0))
                .rounded(gpui::px(4.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(gpui::SharedString::from(kind.title()));
            if is_open || self.hovered_menu == Some(kind) {
                pill = pill.bg(hover_bg);
            }
            let pill_bounds = menu_pill_bounds.clone();
            let title = gpui::div()
                // Record the pill's actual painted left and bottom
                // edges so the dropdown opens right under the hover
                // area. The title's only child is the pill. (Applied
                // before .id(): the method lives on Div, not
                // Stateful<Div>.)
                .on_children_prepainted(move |bounds, _window, _cx| {
                    if let Some(bound) = bounds.first() {
                        pill_bounds[index]
                            .set((f32::from(bound.left()), f32::from(bound.bottom())));
                    }
                })
                .id(("menu-title", index))
                .flex()
                .flex_none()
                .h_full()
                .px_1()
                .items_center()
                .cursor_pointer()
                .text_size(gpui::px(12.0))
                .text_color(text)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        if this.open_menu == Some(kind) {
                            this.open_menu = None;
                        } else {
                            this.open_menu = Some(kind);
                        }
                        this.appearance_open = false;
                        cx.notify();
                    }),
                )
                .on_hover(cx.listener(move |this, hovered, _window, cx| {
                    let mut changed = false;
                    if *hovered {
                        if this.hovered_menu != Some(kind) {
                            this.hovered_menu = Some(kind);
                            changed = true;
                        }
                        if this.open_menu.is_some() && this.open_menu != Some(kind) {
                            this.open_menu = Some(kind);
                            this.appearance_open = false;
                            changed = true;
                        }
                    } else if this.hovered_menu == Some(kind) {
                        this.hovered_menu = None;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }))
                .child(pill);
            bar = bar.child(title);
        }

        let maximized = window.is_maximized();

        bar.child(
            gpui::div()
                .id("title-drag")
                .flex_1()
                .h_full()
                .window_control_area(gpui::WindowControlArea::Drag),
        )
        .child(
            gpui::div()
                .id("title-min")
                .flex()
                .flex_none()
                .w(gpui::px(46.0))
                .h_full()
                .items_center()
                .justify_center()
                .window_control_area(gpui::WindowControlArea::Min)
                .hover(|style| style.bg(hover_bg))
                .child(
                    gpui::svg()
                        .data(include_bytes!("../../../assets/icons/minus.svg"))
                        .size(gpui::px(14.0))
                        .text_color(text),
                ),
        )
        .child(
            gpui::div()
                .id("title-max")
                .flex()
                .flex_none()
                .w(gpui::px(46.0))
                .h_full()
                .items_center()
                .justify_center()
                .window_control_area(gpui::WindowControlArea::Max)
                .hover(|style| style.bg(hover_bg))
                .child(if maximized {
                    gpui::svg()
                        .data(include_bytes!("../../../assets/icons/restore.svg"))
                        .size(gpui::px(14.0))
                        .text_color(text)
                        .into_any_element()
                } else {
                    gpui::svg()
                        .data(include_bytes!("../../../assets/icons/maximize.svg"))
                        .size(gpui::px(14.0))
                        .text_color(text)
                        .into_any_element()
                }),
        )
        .child(
            gpui::div()
                .id("title-close")
                .flex()
                .flex_none()
                .w(gpui::px(46.0))
                .h_full()
                .items_center()
                .justify_center()
                .window_control_area(gpui::WindowControlArea::Close)
                .hover(|style| style.bg(error_color))
                .child(
                    gpui::svg()
                        .data(include_bytes!("../../../assets/icons/x.svg"))
                        .size(gpui::px(14.0))
                        .text_color(text),
                ),
        )
    }

    fn menu_checked(&self, id: Option<CommandId>) -> bool {
        use CommandId::*;
        match id {
            Some(AppearanceDark) => {
                self.active_user_theme.is_none() && self.theme_kind == ThemeKind::Dark
            }
            Some(AppearanceLight) => {
                self.active_user_theme.is_none() && self.theme_kind == ThemeKind::Light
            }
            Some(WordWrap) => self.settings.word_wrap,
            Some(ToggleMatchCase) => self
                .prompt
                .as_ref()
                .map(|p| p.match_case)
                .unwrap_or(self.find_memory.match_case),
            Some(ToggleRegex) => self
                .prompt
                .as_ref()
                .map(|p| p.regex)
                .unwrap_or(self.find_memory.regex),
            Some(ToggleWholeWord) => self
                .prompt
                .as_ref()
                .map(|p| p.whole_word)
                .unwrap_or(self.find_memory.whole_word),
            _ => false,
        }
    }

    fn menu_enabled(&self, id: Option<CommandId>) -> bool {
        match id {
            Some(CommandId::RevertFile) => self
                .document()
                .map(|document| document.path_clone().is_some())
                .unwrap_or(false),
            Some(CommandId::CloseFile) => !self.groups[self.active_group].tabs.is_empty(),
            _ => true,
        }
    }

    fn menu_item(
        &self,
        cx: &mut Context<Self>,
        row: MenuItemRow<'_>,
        index: usize,
    ) -> impl IntoElement {
        let (id, label, shortcut_label, checked, enabled, in_flyout, submenu) = (
            row.id,
            row.label,
            row.shortcut_label,
            row.checked,
            row.enabled,
            row.in_flyout,
            row.submenu,
        );
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let dim = crate::theme::to_rgba(self.theme.ui.line_number);
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        let mut item = gpui::div()
            .id(("menu-item", index))
            .flex()
            .flex_none()
            .items_center()
            .h(gpui::px(28.0))
            .px_2()
            .rounded(gpui::px(4.0))
            .text_size(gpui::px(12.0))
            .text_color(if enabled { text } else { dim })
            .on_hover(cx.listener(move |this, hovered, _window, cx| {
                // Flyout rows must not close their own flyout on hover.
                if *hovered && !in_flyout {
                    let show = id == Some(CommandId::Appearance);
                    if this.appearance_open != show {
                        this.appearance_open = show;
                        if show {
                            // The themes folder may have changed since
                            // the flyout was last shown.
                            this.reload_user_themes();
                        }
                        cx.notify();
                    }
                }
            }))
            // Act on press, not click: dispatching closes the menu (unmounting
            // this item), so a click event would never land.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _event, window, cx| {
                    if enabled && let Some(id) = id {
                        this.dispatch_command(id, window, cx);
                    }
                }),
            )
            .child(
                gpui::div()
                    .flex_none()
                    .w(gpui::px(16.0))
                    .text_size(gpui::px(12.0))
                    .text_color(if enabled { text } else { dim })
                    .child(gpui::SharedString::from(if checked { "✓" } else { "" })),
            )
            .child(gpui::div().flex_1().child(gpui::SharedString::from(label)))
            .child(
                gpui::div()
                    .flex_none()
                    .text_size(gpui::px(12.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from(if submenu {
                        "›"
                    } else {
                        shortcut_label
                    })),
            );
        if enabled {
            item = item.cursor_pointer().hover(|style| style.bg(hover_bg));
        }
        item
    }

    /// The open menu's dropdown, painted as a top layer (last in the root)
    /// so it floats over the workspace. Its left edge and top follow the
    /// clicked title's actual painted hover pill, so it opens right under
    /// the hover area, like VS Code.
    fn menu_dropdown_view(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(kind) = self.open_menu else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);

        // The measured pill bounds are recorded by the titles' prepaint
        // listeners; the estimates cover only the pre-first-frame case.
        let (mut x, mut top) = MenuKind::ALL
            .iter()
            .position(|k| *k == kind)
            .and_then(|index| self.menu_pill_bounds.get(index))
            .map_or((0.0, 0.0), |cell| cell.get());
        if x <= 0.0 {
            // Logo slot + the title's px_1 inset, then preceding titles.
            x = 38.0;
            for preceding in MenuKind::ALL.iter().take_while(|k| **k != kind) {
                x += 24.0
                    + ui_text_width_w(window, preceding.title(), 12.0, gpui::FontWeight::SEMIBOLD);
            }
        }
        if top <= 0.0 {
            // The 12 px pill is about 23 px tall, centred in the bar.
            top = TITLE_BAR_HEIGHT - 5.0;
        }
        let mut card = gpui::div()
            .id("menu-dropdown")
            .absolute()
            .top(gpui::px(top))
            .left(gpui::px(x))
            .flex()
            .flex_col()
            .flex_none()
            .w(gpui::px(230.0))
            .p_1()
            .bg(panel)
            .border_1()
            .border_color(border)
            .rounded(gpui::px(6.0))
            // Presses inside the dropdown must not reach the root handler
            // (which closes the menu on any outside press) before the
            // item's click lands.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            );
        for (index, def) in crate::commands::menu_commands(kind).enumerate() {
            if def.separator {
                card = card.child(
                    gpui::div()
                        .flex_none()
                        .h(gpui::px(1.0))
                        .mx_2()
                        .my_1()
                        .bg(border),
                );
                continue;
            }
            let checked = self.menu_checked(def.id);
            let enabled = self.menu_enabled(def.id);
            card = card.child(self.menu_item(
                cx,
                MenuItemRow {
                    id: def.id,
                    label: def.label,
                    shortcut_label: def.shortcut_label,
                    checked,
                    enabled,
                    in_flyout: false,
                    submenu: def.id == Some(CommandId::Appearance),
                },
                index,
            ));
        }
        // The Theme flyout is a sibling of the card, inside a full-window
        // layer: as a child of the card it sticks out past the card's right
        // edge, and GPUI hit-testing prunes subtrees outside the parent
        // hitbox, so its items would never receive presses.
        let mut layers = gpui::div()
            .id("menu-dropdown-layer")
            .absolute()
            .top(gpui::px(0.0))
            .left(gpui::px(0.0))
            .w_full()
            .h_full()
            .child(card);
        if kind == MenuKind::View && self.appearance_open {
            let mut flyout = gpui::div()
                .id("menu-appearance-flyout")
                .absolute()
                .left(gpui::px(x + 220.0))
                .top(gpui::px(top + 2.0))
                .flex()
                .flex_col()
                .flex_none()
                .w(gpui::px(200.0))
                .p_1()
                .bg(panel)
                .border_1()
                .border_color(border)
                .rounded(gpui::px(6.0))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|_this, _event, _window, cx| {
                        cx.stop_propagation();
                    }),
                );
            let mut fly_index = 100;
            let separator = || {
                gpui::div()
                    .flex_none()
                    .h(gpui::px(1.0))
                    .mx_2()
                    .my_1()
                    .bg(border)
            };
            for fid in [CommandId::AppearanceDark, CommandId::AppearanceLight] {
                if let Some(fdef) = crate::commands::COMMANDS.iter().find(|d| d.id == Some(fid)) {
                    let fchecked = self.menu_checked(Some(fid));
                    flyout = flyout.child(self.menu_item(
                        cx,
                        MenuItemRow {
                            id: Some(fid),
                            label: fdef.label,
                            shortcut_label: fdef.shortcut_label,
                            checked: fchecked,
                            enabled: true,
                            in_flyout: true,
                            submenu: false,
                        },
                        fly_index,
                    ));
                    fly_index += 1;
                }
            }
            if !self.user_themes.is_empty() {
                flyout = flyout.child(separator());
            }
            for (index, user) in self.user_themes.iter().enumerate() {
                let checked = self.active_user_theme.as_deref() == Some(user.file_name.as_str());
                flyout = flyout.child(self.menu_item(
                    cx,
                    MenuItemRow {
                        id: Some(CommandId::UserTheme(index)),
                        label: &user.label,
                        shortcut_label: "",
                        checked,
                        enabled: true,
                        in_flyout: true,
                        submenu: false,
                    },
                    fly_index,
                ));
                fly_index += 1;
            }
            flyout = flyout.child(separator());
            if let Some(fdef) = crate::commands::COMMANDS
                .iter()
                .find(|d| d.id == Some(CommandId::OpenThemesFolder))
            {
                flyout = flyout.child(self.menu_item(
                    cx,
                    MenuItemRow {
                        id: Some(CommandId::OpenThemesFolder),
                        label: fdef.label,
                        shortcut_label: fdef.shortcut_label,
                        checked: false,
                        enabled: true,
                        in_flyout: true,
                        submenu: false,
                    },
                    fly_index,
                ));
            }
            layers = layers.child(flyout);
        }
        layers.into_any_element()
    }

    /// About modal: app name and version, closed by Esc/Enter or the button.
    fn about_modal_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.about_open {
            return gpui::div().into_any_element();
        }
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);

        let card = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(gpui::px(320.0))
            .p_4()
            .bg(panel)
            .border_1()
            .border_color(border)
            .child(
                gpui::div()
                    .text_size(gpui::px(16.0))
                    .text_color(text_color)
                    .child(gpui::SharedString::from("Fasditor")),
            )
            .child(
                gpui::div()
                    .text_size(gpui::px(13.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from(format!(
                        "Version {}",
                        env!("CARGO_PKG_VERSION")
                    ))),
            )
            .child(
                gpui::div()
                    .text_size(gpui::px(13.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from("A small, fast code editor.")),
            )
            .child(
                gpui::div().flex().justify_end().child(
                    gpui::div()
                        .id("about-close")
                        .flex_none()
                        .h(gpui::px(28.0))
                        .px_3()
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(border)
                        .bg(panel)
                        .cursor_pointer()
                        .text_size(gpui::px(13.0))
                        .text_color(text_color)
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.about_open = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(gpui::SharedString::from("OK")),
                ),
            );

        gpui::div()
            .id("about-modal")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .track_focus(&self.modal_handle)
            .bg(gpui::Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.5,
            })
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" | "enter" => {
                        this.about_open = false;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }
                    _ => {}
                }
                cx.stop_propagation();
            }))
            .child(card)
            .into_any_element()
    }

    /// The status bar (chrome surface): sidebar toggle, line/column,
    /// transient message area, the Live indicator while the server
    /// runs, then line ending / indentation / language on the right.
    /// Document segments hide when no tab is ready. The live-server
    /// and terminal buttons live in the title bar (DECISIONS 0017).
    fn status_bar_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chrome = crate::theme::to_rgba(self.theme.ui.chrome);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);

        let mut bar = gpui::div()
            .id("status-bar")
            .flex()
            .flex_none()
            .w_full()
            .h(gpui::px(24.0))
            .items_center()
            .bg(chrome)
            .text_size(gpui::px(12.0))
            // Clicks here must not fall through to the editor caret logic.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .child(
                gpui::div()
                    .id("status-sidebar-toggle")
                    .flex()
                    .flex_none()
                    .w(gpui::px(26.0))
                    .h_full()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(hover_bg))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.context_menu = None;
                        this.toggle_sidebar(cx);
                    }))
                    .child(
                        gpui::svg()
                            .data(include_bytes!("../../../assets/icons/panel-left.svg"))
                            .size(gpui::px(14.0))
                            .text_color(if self.sidebar_visible { text } else { muted }),
                    ),
            );

        let doc_segments = self.document().map(|document| {
            let head = document.selection.head();
            let line = document.buffer().line_of(head);
            let column = head - document.buffer().line_content_bounds(line).start + 1;
            let indent = match document.indent() {
                fasditor_core::Indent::Spaces(n) => format!("Spaces: {n}"),
                fasditor_core::Indent::Tabs => "Tabs".to_string(),
            };
            let ending = match document.buffer().line_ending() {
                fasditor_core::LineEnding::Lf => "LF",
                fasditor_core::LineEnding::CrLf => "CRLF",
            };
            (
                format!("Line {}, Column {}", line + 1, column),
                ending,
                indent,
                document.language().display_name().to_string(),
            )
        });
        if let Some((line_col, ..)) = &doc_segments {
            bar = bar.child(
                gpui::div()
                    .id("status-line-col")
                    .flex_none()
                    .h_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(|style| style.bg(hover_bg))
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.open_go_to_line(window, cx);
                    }))
                    .child(gpui::SharedString::from(line_col.clone())),
            );
        }

        let (message, message_color) = match &self.status_message {
            Some(message) => (
                message.text.clone(),
                if message.is_error { error_color } else { text },
            ),
            None => (String::new(), text),
        };
        bar = bar.child(
            gpui::div()
                .id("status-message")
                .flex_1()
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .text_color(message_color)
                .child(gpui::SharedString::from(message)),
        );

        if let Some(server) = &self.live_server {
            let port = server.port;
            bar = bar.child(
                gpui::div()
                    .id("status-live")
                    .flex_none()
                    .h_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(|style| style.bg(hover_bg))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.toggle_live_server(cx);
                    }))
                    .child(gpui::SharedString::from(format!("Live: {port}"))),
            );
        }

        if let Some((_, ending, indent, language)) = &doc_segments {
            bar = bar
                .child(
                    gpui::div()
                        .id("status-ending")
                        .flex_none()
                        .h_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(|style| style.bg(hover_bg))
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            this.toggle_line_ending(cx);
                        }))
                        .child(gpui::SharedString::from(*ending)),
                )
                .child(
                    gpui::div()
                        .flex_none()
                        .h_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .text_color(muted)
                        .child(gpui::SharedString::from(indent.as_str())),
                )
                .child(
                    gpui::div()
                        .flex_none()
                        .h_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .text_color(muted)
                        .child(gpui::SharedString::from(language.as_str())),
                );
        }

        bar
    }

    fn context_menu_item(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        label: &str,
        action: ContextMenuAction,
        danger: bool,
    ) -> impl IntoElement {
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let fg = if danger {
            crate::theme::to_rgba(self.theme.ui.error)
        } else {
            text
        };
        let hover_bg = crate::theme::to_rgba(self.theme.ui.hover);
        gpui::div()
            .id(id)
            .flex()
            .items_center()
            .flex_none()
            .h(gpui::px(28.0))
            .px_2()
            .cursor_pointer()
            .text_size(gpui::px(12.0))
            .text_color(fg)
            .hover(|style| style.bg(hover_bg))
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.context_menu_action(action, window, cx);
            }))
            .child(gpui::SharedString::from(label.to_string()))
    }

    /// The sidebar context menu: a transparent full-window scrim that closes
    /// it on any outside click, plus the menu card at the click point
    /// (clamped inside the window). The card swallows mouse-downs so item
    /// clicks are not mistaken for outside clicks.
    fn context_menu_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(menu) = &self.context_menu else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);

        let mut card = gpui::div()
            .flex()
            .flex_col()
            .flex_none()
            .w(gpui::px(220.0))
            .p_1()
            .bg(panel)
            .border_1()
            .border_color(border);
        let item_count = if menu.is_dir { 6.0 } else { 4.0 };
        if menu.is_dir {
            card = card
                .child(self.context_menu_item(
                    cx,
                    "ctx-new-file",
                    "New File…",
                    ContextMenuAction::NewFile,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-rename",
                    "Rename…",
                    ContextMenuAction::Rename,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-open",
                    "Open Folder…",
                    ContextMenuAction::Reveal,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-copy-path",
                    "Copy Path",
                    ContextMenuAction::CopyPath,
                    false,
                ))
                .child(
                    gpui::div()
                        .flex_none()
                        .h(gpui::px(1.0))
                        .mx_2()
                        .my_1()
                        .bg(border),
                )
                .child(self.context_menu_item(
                    cx,
                    "ctx-new-folder",
                    "New Folder…",
                    ContextMenuAction::NewFolder,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-delete",
                    "Delete Folder",
                    ContextMenuAction::Delete,
                    true,
                ));
        } else {
            card = card
                .child(self.context_menu_item(
                    cx,
                    "ctx-rename",
                    "Rename…",
                    ContextMenuAction::Rename,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-delete",
                    "Delete File",
                    ContextMenuAction::Delete,
                    true,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-open",
                    "Open Containing Folder…",
                    ContextMenuAction::Reveal,
                    false,
                ))
                .child(self.context_menu_item(
                    cx,
                    "ctx-copy-path",
                    "Copy Path",
                    ContextMenuAction::CopyPath,
                    false,
                ));
        }
        // 28 px per item, ~9 px for the separator, 8 px of card padding.
        let menu_height = item_count * 28.0 + if menu.is_dir { 9.0 } else { 0.0 } + 8.0;
        let x = menu.x.min((self.window_size.0 - 224.0).max(0.0));
        let y = menu
            .y
            .min((self.window_size.1 - menu_height - 4.0).max(0.0));
        let card = card
            .absolute()
            .top(gpui::px(y))
            .left(gpui::px(x))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            );

        gpui::div()
            .id("context-menu-scrim")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    this.close_context_menu(window, cx);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _event, window, cx| {
                    cx.stop_propagation();
                    this.close_context_menu(window, cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    /// Delete confirmation modal: same shape as the close modal. Enter
    /// deletes, Esc cancels; the file only moves to the Recycle Bin.
    fn delete_modal_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = &self.pending_delete else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);

        let name = pending
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("item");
        let title = if pending.is_dir {
            "Delete Folder?"
        } else {
            "Delete File?"
        };
        let mut message = format!("\"{name}\" will be moved to the Recycle Bin.");
        // Deleting closes every tab under the path; say so plainly when
        // that would discard unsaved changes.
        let unsaved_tab_open = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter())
            .any(|tab| match &tab.state {
                TabState::Ready(document) => {
                    document.history().is_modified()
                        && tab
                            .path
                            .as_deref()
                            .map(|p| p.starts_with(&pending.path))
                            .unwrap_or(false)
                }
                _ => false,
            });
        if unsaved_tab_open {
            message.push_str(" Open tabs under it have unsaved changes that will be lost.");
        }

        let button = |cx: &mut Context<Self>, id: &'static str, label: &str, delete: bool| {
            let mut div = gpui::div()
                .id(id)
                .flex_none()
                .h(gpui::px(28.0))
                .px_3()
                .flex()
                .items_center()
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .text_size(gpui::px(13.0))
                .child(gpui::SharedString::from(label.to_string()));
            div = if delete {
                div.bg(error_color).text_color(editor_bg)
            } else {
                div.bg(panel).text_color(text_color)
            };
            div.on_click(cx.listener(move |this, _event, window, cx| {
                if delete {
                    this.confirm_delete(cx);
                } else {
                    this.cancel_delete(window, cx);
                }
            }))
        };

        let mut card = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(gpui::px(380.0))
            .p_4()
            .bg(panel)
            .border_1()
            .border_color(border)
            .child(
                gpui::div()
                    .text_size(gpui::px(14.0))
                    .text_color(text_color)
                    .child(gpui::SharedString::from(title)),
            )
            .child(
                gpui::div()
                    .text_size(gpui::px(13.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from(message)),
            );
        if let Some(error) = &pending.error {
            card = card.child(
                gpui::div()
                    .text_size(gpui::px(12.0))
                    .text_color(error_color)
                    .child(gpui::SharedString::from(error.clone())),
            );
        }
        card = card.child(
            gpui::div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(cx, "delete-cancel", "Cancel", false))
                .child(button(cx, "delete-confirm", "Delete", true)),
        );

        gpui::div()
            .id("delete-modal")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .track_focus(&self.modal_handle)
            .bg(gpui::Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.5,
            })
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.cancel_delete(window, cx),
                    "enter" => this.confirm_delete(cx),
                    _ => {}
                }
                cx.stop_propagation();
            }))
            .child(card)
            .into_any_element()
    }

    /// Revert confirmation modal: same shape as the delete modal.
    /// Enter reverts, Esc cancels.
    fn revert_modal_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = &self.pending_revert else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);

        let name = self
            .tab_document(pending.tab_id)
            .map(|document| document.title_string())
            .unwrap_or_else(|| "The file".to_string());
        let message =
            format!("\"{name}\" will be reloaded from disk. Unsaved changes will be lost.");

        let button = |cx: &mut Context<Self>, id: &'static str, label: &str, confirm: bool| {
            let mut div = gpui::div()
                .id(id)
                .flex_none()
                .h(gpui::px(28.0))
                .px_3()
                .flex()
                .items_center()
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .text_size(gpui::px(13.0))
                .child(gpui::SharedString::from(label.to_string()));
            div = if confirm {
                div.bg(error_color).text_color(editor_bg)
            } else {
                div.bg(panel).text_color(text_color)
            };
            div.on_click(cx.listener(move |this, _event, window, cx| {
                if confirm {
                    this.confirm_revert(cx);
                } else {
                    this.cancel_revert(window, cx);
                }
            }))
        };

        let mut card = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(gpui::px(380.0))
            .p_4()
            .bg(panel)
            .border_1()
            .border_color(border)
            .child(
                gpui::div()
                    .text_size(gpui::px(14.0))
                    .text_color(text_color)
                    .child(gpui::SharedString::from("Revert File?")),
            )
            .child(
                gpui::div()
                    .text_size(gpui::px(13.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from(message)),
            );
        if let Some(error) = &pending.error {
            card = card.child(
                gpui::div()
                    .text_size(gpui::px(12.0))
                    .text_color(error_color)
                    .child(gpui::SharedString::from(error.clone())),
            );
        }
        card = card.child(
            gpui::div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(cx, "revert-cancel", "Cancel", false))
                .child(button(cx, "revert-confirm", "Revert", true)),
        );

        gpui::div()
            .id("revert-modal")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .track_focus(&self.modal_handle)
            .bg(gpui::Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.5,
            })
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.cancel_revert(window, cx),
                    "enter" => this.confirm_revert(cx),
                    _ => {}
                }
                cx.stop_propagation();
            }))
            .child(card)
            .into_any_element()
    }

    /// The unsaved-changes confirmation modal: a scrim over the whole window
    /// with a centered card. Enter saves, Esc cancels; every other key is
    /// swallowed so the document behind cannot be edited while it is up.
    fn close_modal_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(pending) = &self.pending_close else {
            return gpui::div().into_any_element();
        };
        let Some(document) = self.tab_document(pending.tab_id) else {
            return gpui::div().into_any_element();
        };
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text_color = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let accent = crate::theme::to_rgba(self.theme.ui.accent);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let error_color = crate::theme::to_rgba(self.theme.ui.error);

        let message = if document.path_clone().is_some() {
            format!(
                "\"{}\" has unsaved changes. Do you want to save before closing?",
                document.title_string()
            )
        } else {
            "Your untitled document has unsaved changes. Do you want to save it before closing?"
                .to_string()
        };

        let button = |cx: &mut Context<Self>, id: &'static str, label: &str, style: ModalButton| {
            let mut div = gpui::div()
                .id(id)
                .flex_none()
                .h(gpui::px(28.0))
                .px_3()
                .flex()
                .items_center()
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .text_size(gpui::px(13.0))
                .child(gpui::SharedString::from(label.to_string()));
            div = match style {
                ModalButton::Save => div.bg(accent).text_color(editor_bg),
                ModalButton::Discard => div.bg(panel).text_color(error_color),
                ModalButton::Cancel => div.bg(panel).text_color(text_color),
            };
            div.on_click(cx.listener(move |this, _event, window, cx| match style {
                ModalButton::Save => this.confirm_close_save(cx),
                ModalButton::Discard => this.confirm_close_discard(window, cx),
                ModalButton::Cancel => this.confirm_close_cancel(window, cx),
            }))
        };

        let mut card = gpui::div()
            .flex()
            .flex_col()
            .gap_3()
            .w(gpui::px(380.0))
            .p_4()
            .bg(panel)
            .border_1()
            .border_color(border)
            .child(
                gpui::div()
                    .text_size(gpui::px(14.0))
                    .text_color(text_color)
                    .child(gpui::SharedString::from("Unsaved changes")),
            )
            .child(
                gpui::div()
                    .text_size(gpui::px(13.0))
                    .text_color(muted)
                    .child(gpui::SharedString::from(message)),
            );
        if let Some(error) = &pending.error {
            card = card.child(
                gpui::div()
                    .text_size(gpui::px(12.0))
                    .text_color(error_color)
                    .child(gpui::SharedString::from(error.clone())),
            );
        }
        card = card.child(
            gpui::div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(
                    cx,
                    "close-discard",
                    "Don't Save",
                    ModalButton::Discard,
                ))
                .child(button(cx, "close-cancel", "Cancel", ModalButton::Cancel))
                .child(button(cx, "close-save", "Save", ModalButton::Save)),
        );

        gpui::div()
            .id("close-modal")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .track_focus(&self.modal_handle)
            .bg(gpui::Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.5,
            })
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.confirm_close_cancel(window, cx),
                    "enter" => this.confirm_close_save(cx),
                    _ => {}
                }
                cx.stop_propagation();
            }))
            .child(card)
            .into_any_element()
    }

    /// Centered muted one-liner for the empty / loading / error states.
    /// Empty-editor welcome list (VS Code style): the three ways to
    /// get a file in, centred, labels left and shortcuts right.
    fn welcome_view(&self) -> gpui::Div {
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let dim = crate::theme::to_rgba(self.theme.ui.line_number);
        let mut list = gpui::div().flex().flex_col().gap_3().w(gpui::px(300.0));
        for (label, shortcut) in [
            ("New File", "Ctrl + N"),
            ("Open File", "Ctrl + O"),
            ("Open Folder", "Ctrl + Shift + O"),
        ] {
            list = list.child(
                gpui::div()
                    .flex()
                    .w_full()
                    .justify_between()
                    .child(
                        gpui::div()
                            .text_size(gpui::px(FONT_SIZE))
                            .text_color(muted)
                            .child(gpui::SharedString::from(label)),
                    )
                    .child(
                        gpui::div()
                            .text_size(gpui::px(FONT_SIZE))
                            .text_color(dim)
                            .child(gpui::SharedString::from(shortcut)),
                    ),
            );
        }
        gpui::div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(list)
    }

    fn message_view(&self, text: &str) -> gpui::Div {
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        gpui::div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .text_size(gpui::px(FONT_SIZE))
            .text_color(muted)
            .child(gpui::SharedString::from(text.to_string()))
    }

    /// Error tab body: a warning triangle above the reason, clipped to the
    /// editor column so a long OS message can never spill over the sidebar.
    fn error_view(&self, text: &str) -> gpui::Div {
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let warning = crate::theme::to_rgba(self.theme.ui.warning);
        gpui::div()
            .size_full()
            .min_w(gpui::px(0.0))
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(
                gpui::svg()
                    .data(include_bytes!(
                        "../../../assets/icons/triangle-exclamation.svg"
                    ))
                    .size(gpui::px(44.0))
                    .text_color(warning),
            )
            .child(
                gpui::div()
                    .w_full()
                    .min_w(gpui::px(0.0))
                    .flex()
                    .justify_center()
                    .child(
                        gpui::div()
                            .min_w(gpui::px(0.0))
                            .truncate()
                            .text_size(gpui::px(FONT_SIZE))
                            .text_color(muted)
                            .child(gpui::SharedString::from(text.to_string())),
                    ),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The window size is authoritative for window-level geometry (menus,
        // sidebar). The editor mirrors its own column's viewport into
        // `viewport` at paint; keep it there so key handlers measure the
        // caret against the real text area. Only fall back to the window size
        // before the first paint (no tab open).
        let size = window.viewport_size();
        self.window_size = (f32::from(size.width), f32::from(size.height));
        let group_viewport = self
            .groups
            .get(self.active_group)
            .map_or((0.0, 0.0), |group| group.viewport);
        self.viewport = if group_viewport.0 > 0.0 && group_viewport.1 > 0.0 {
            group_viewport
        } else {
            self.window_size
        };
        self.cache_window_bounds(window);
        for group_index in 0..self.groups.len() {
            self.maybe_reparse_group(group_index, cx);
        }
        self.refresh_folds();
        self.refresh_matches_for_render();
        if self.refocus_editor {
            self.refocus_editor = false;
            window.focus(&self.focus_handle, cx);
        }
        // A save-completed tab close may be one step of a whole-window
        // close; continue it now that a Window is at hand.
        if self.resume_window_close {
            self.resume_window_close = false;
            if self.close_window_pending {
                self.continue_window_close(window, cx);
            }
        }
        if self.resume_close_all {
            self.resume_close_all = false;
            if self.close_all_pending {
                self.continue_close_all(window, cx);
            }
        }
        if let Some(pending) = &self.pending_close
            && self.tab_document(pending.tab_id).is_none()
        {
            self.pending_close = None;
        }
        // Title follows the active tab. Done here rather than in the parent
        // view because this render is the one that runs on edits.
        let title = self.window_title();
        if self.title_cache.as_deref() != Some(title.as_str()) {
            self.title_cache = Some(title.clone());
            window.set_window_title(&title);
        }

        let entity = cx.entity();
        // min_h(0) lets the workspace shrink when the prompt bar appears;
        // without it the full-height editor content pushes the bar below
        // the window.
        let mut workspace = gpui::div()
            .flex()
            .flex_1()
            .w_full()
            .min_h(gpui::px(0.0))
            .relative();
        if self.sidebar_visible {
            workspace = workspace
                .child(self.sidebar_view(cx))
                .child(self.divider_view(cx));
        }
        // One column per editor group, widths by flex weight, with a
        // draggable divider between neighbours.
        for group_index in 0..self.groups.len() {
            if group_index > 0 {
                workspace = workspace.child(self.group_divider_view(group_index - 1, cx));
            }
            let mut column = gpui::div()
                // A lone column always takes the full workspace width,
                // whatever split weight it was saved with.
                .flex_grow(if self.groups.len() == 1 {
                    1.0
                } else {
                    self.groups[group_index].width_weight
                })
                .flex_shrink(1.0)
                .flex_basis(gpui::relative(0.0))
                .min_w(gpui::px(0.0))
                .flex()
                .flex_col()
                .h_full()
                .min_h(gpui::px(0.0));
            if self.strip_shown(group_index) {
                column = column.child(self.tab_strip(group_index, cx));
            }
            let body = gpui::div().flex_1().size_full().min_h(gpui::px(0.0));
            column = match self.state_for(group_index) {
                EditorStateView::Ready(_, _) => {
                    column.child(body.child(EditorElement::new(entity.clone(), group_index)))
                }
                EditorStateView::Hint => column.child(body.child(self.welcome_view())),
                EditorStateView::Loading => column.child(body.child(self.message_view("Loading…"))),
                EditorStateView::Error { error } => {
                    let message = match error {
                        LoadError::NotUtf8 => "Only UTF-8 text files are supported.".to_string(),
                        LoadError::Other(detail) => detail.clone(),
                    };
                    column.child(body.child(self.error_view(&message)))
                }
            };
            workspace = workspace.child(column);
        }
        // The fixed icon overlay at the workspace's top-right corner
        // (shown when any tab is open): absolute over the last
        // group's tab-bar row only, so the editor columns below own
        // the full width and there is no empty holder column. Split
        // divides only the groups area; the overlay stays put and
        // never follows the active group.
        if self.groups.iter().any(|group| !group.tabs.is_empty()) {
            workspace = workspace.child(self.tab_bar_actions(cx));
        }

        gpui::div()
            .id("editor-root")
            .font_family(crate::font::UI_FAMILY)
            .bg(crate::theme::to_rgba(self.theme.ui.editor))
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event, window, cx| {
                if this.key_down(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                let shift = event.modifiers.shift;
                let control = event.modifiers.control;
                this.scroll_wheel(event.delta, shift, control, event.position, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.mouse_down(event, window, cx);
                }),
            )
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, _window, cx| {
                    let x = f32::from(event.position.x);
                    let hovered = this.gutter_hover_at(event.position);
                    if hovered != this.gutter_hover {
                        this.gutter_hover = hovered;
                        cx.notify();
                    }
                    let scrollbar_hover = this.scrollbar_hover_at(event.position);
                    if scrollbar_hover != this.scrollbar_hover {
                        let previous = this.scrollbar_hover;
                        this.scrollbar_hover = scrollbar_hover;
                        if let Some(kind) = scrollbar_hover {
                            this.wake_scrollbar(kind, cx);
                        } else if let Some(kind) = previous {
                            this.wake_scrollbar(kind, cx);
                        }
                        cx.notify();
                    }
                    this.scrollbar_drag_move(event.position, cx);
                    this.group_drag_move(x, cx);
                    this.divider_move(x, cx);
                    this.mouse_drag(event.position, cx);
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    let was_dragging = this.divider_dragging
                        || this.drag_anchor.is_some()
                        || this.scrollbar_drag.is_some();
                    let was_divider_drag = this.divider_dragging;
                    let was_group_drag = this.group_drag.is_some();
                    this.divider_dragging = false;
                    this.drag_anchor = None;
                    this.group_drag = None;
                    this.scrollbar_drag = None;
                    if was_divider_drag {
                        this.save_settings_now();
                    }
                    if was_group_drag {
                        this.save_session_now();
                    }
                    if was_dragging {
                        cx.notify();
                    }
                }),
            )
            .child(self.title_bar_view(window, cx))
            .child(workspace)
            .children(self.prompt.is_some().then(|| self.prompt_bar(window, cx)))
            .child(self.status_bar_view(cx))
            .children(
                self.pending_close
                    .is_some()
                    .then(|| self.close_modal_view(cx)),
            )
            .children(
                self.pending_delete
                    .is_some()
                    .then(|| self.delete_modal_view(cx)),
            )
            .children(
                self.pending_revert
                    .is_some()
                    .then(|| self.revert_modal_view(cx)),
            )
            .children(
                self.context_menu
                    .is_some()
                    .then(|| self.context_menu_view(cx)),
            )
            .children(
                self.open_menu
                    .is_some()
                    .then(|| self.menu_dropdown_view(window, cx)),
            )
            .children(self.about_open.then(|| self.about_modal_view(cx)))
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(prompt) = &self.prompt
            && self.prompt_active_input
        {
            let field = prompt.field();
            let start = str_utf16_to_char(&field.text, range_utf16.start);
            let end = str_utf16_to_char(&field.text, range_utf16.end).max(start);
            adjusted_range.replace(range_utf16);
            let slice: String = field.chars()[start..end].iter().collect();
            return Some(slice);
        }
        let start = self.utf16_to_char(range_utf16.start);
        let end = self.utf16_to_char(range_utf16.end).max(start);
        adjusted_range.replace(range_utf16);
        self.document()
            .map(|document| document.buffer().slice(start..end))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(prompt) = &self.prompt
            && self.prompt_active_input
        {
            let field = prompt.field();
            let range = field.sel_range();
            return Some(UTF16Selection {
                range: str_char_to_utf16(&field.text, range.start)
                    ..str_char_to_utf16(&field.text, range.end),
                reversed: field.caret == range.start && !field.sel_range().is_empty(),
            });
        }
        let document = self.document()?;
        let range = document.selection.range();
        let start = self.char_to_utf16(range.start);
        let end = self.char_to_utf16(range.end);
        let reversed = document.selection.head() == range.start && !document.selection.is_empty();
        Some(UTF16Selection {
            range: start..end,
            reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        if self.prompt_is_active() {
            return None;
        }
        self.document()?.marked_utf16.clone()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_is_active() {
            return;
        }
        if let Some(document) = self.document_mut() {
            document.marked_utf16 = None;
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_is_active() {
            self.prompt_ime_replace(range_utf16, text, cx);
            self.ensure_prompt_visible(window);
            return;
        }
        if let Some(range) = range_utf16 {
            let start = self.utf16_to_char(range.start);
            let end = self.utf16_to_char(range.end);
            if let Some(document) = self.document_mut() {
                document.selection = Selection::new(start, end);
            }
        }
        if text.is_empty() {
            self.delete_unit(false, true, cx);
        } else {
            self.insert_text(text, cx);
        }
        self.scroll_caret_into_view();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_is_active() {
            // Composition inside the prompt bar edits the field directly;
            // marked-range tracking is a document-only concern for now.
            self.prompt_ime_replace(range_utf16, new_text, cx);
            self.ensure_prompt_visible(window);
            return;
        }
        // Range precedence mirrors GPUI's own input example: an explicit range, then the
        // composition already in progress, then the selection.
        let (start, end) = if let Some(range) = range_utf16 {
            (
                self.utf16_to_char(range.start),
                self.utf16_to_char(range.end),
            )
        } else if let Some(range) = self.document().and_then(|d| d.marked_utf16.clone()) {
            (
                self.utf16_to_char(range.start),
                self.utf16_to_char(range.end),
            )
        } else if let Some(document) = self.document() {
            let range = document.selection.range();
            (range.start, range.end)
        } else {
            return;
        };

        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        let change = edit::replace(&mut document.buffer_mut(), start..end, new_text);
        let head = start + new_text.chars().count();
        let after = Selection::caret(head);
        let edit_info = edit_info(&document.buffer(), &change);
        document.selection = after;
        // Each composition update is its own step, so undo never leaves a gap.
        document
            .history_mut()
            .record(change, EditKind::Other, before, after);
        document.marked_utf16 = if new_text.is_empty() {
            None
        } else {
            let start16 = document.buffer().char_to_utf16(start);
            Some(start16..start16 + new_text.encode_utf16().count())
        };
        self.note_edit(&edit_info);
        cx.notify();
        self.scroll_caret_into_view();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _element_bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        // Only places the IME candidate window; GPUI falls back to the element bounds.
        None
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        // The platform asks in UTF-16 offsets; our indices are chars.
        self.point_to_char(point)
            .map(|index| self.char_to_utf16(index))
    }
}

/// Reads the file off the UI thread, then hands the result back to its tab.
fn load_in_background(path: PathBuf, tab_id: u64, cx: &mut Context<Editor>) {
    cx.spawn(async move |this, cx| {
        let read_path = path.clone();
        let result = cx
            .background_spawn(async move { read_text_file(&read_path).map_err(load_error_of) })
            .await;
        this.update(cx, |view, cx| view.apply_read(tab_id, path, result, cx))
            .ok();
    })
    .detach();
}

/// `git` is a console program; a GUI-subsystem app spawning it would flash a
/// console window on every status check, so hide that child console on Windows.
#[cfg(windows)]
fn git_command() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("git");
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
fn git_command() -> std::process::Command {
    std::process::Command::new("git")
}

/// Run one git query with arguments only (no shell), without optional index
/// locks or any inherited stdin. Returns `None` when git is missing or the
/// command fails; callers treat that as "not a repository".
fn git_output(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    git_command()
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
}

/// Read git status for the opened folder. The first call resolves the repo
/// prefix; later calls reuse it, so one `git status` process per trigger is
/// the only background work. Paths are returned relative to `root`.
fn read_git_status(root: &Path, prefix: Option<String>) -> Option<(String, Vec<GitEntry>)> {
    let prefix = match prefix {
        Some(prefix) => prefix,
        None => {
            let probe = git_output(root, &["rev-parse", "--show-prefix"])?;
            if !probe.status.success() {
                return None;
            }
            String::from_utf8_lossy(&probe.stdout).trim().to_string()
        }
    };
    let output = git_output(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ],
    )?;
    if !output.status.success() {
        return None;
    }
    let mut entries = parse_git_status(&output.stdout);
    if !prefix.is_empty() {
        entries = entries
            .into_iter()
            .filter_map(|mut entry| {
                let stripped = entry.path.strip_prefix(&prefix)?.to_string();
                entry.path = stripped;
                Some(entry)
            })
            .collect();
    }
    Some((prefix, entries))
}

/// Map a core file error onto what the loading screen shows. The not-UTF-8 case
/// keeps its own variant because the message names the file and the rule.
fn load_error_of(error: FileError) -> LoadError {
    match error {
        FileError::NotUtf8 => LoadError::NotUtf8,
        other => LoadError::Other(other.to_string()),
    }
}

#[cfg(test)]
mod edit_cache_tests {
    use super::*;

    fn document(text: &str) -> Document {
        let mut doc = Document::blank("t".to_string());
        {
            let mut shared = doc.shared_mut();
            shared.buffer = TextBuffer::from_string(text.to_string());
            shared.longest_cache = Some((
                shared.history.revision(),
                shared.buffer.longest_line_chars(),
            ));
        }
        let revision = doc.history().revision();
        let ranges = fold_ranges(&doc.buffer());
        doc.folds = ranges;
        doc.folds_revision = Some(revision);
        doc
    }

    fn apply(doc: &mut Document, range: Range<usize>, text: &str) {
        let before = doc.selection;
        let change = edit::replace(&mut doc.buffer_mut(), range, text);
        let after = Selection::caret(change.end());
        let info = edit_info(&doc.buffer(), &change);
        doc.history_mut()
            .record(change, EditKind::Other, before, after);
        doc.note_edit_longest(&info);
        doc.note_edit_folds(&info);
    }

    #[test]
    fn max_scroll_start_reaches_last_visible_line() {
        let doc = document("a\nb\nc\nd");
        assert_eq!(doc.max_scroll_start(false, 0), (3, 0));
        let mut folded = document("a\nb\nc\nd");
        folded.folded.insert(0);
        folded.folds = vec![FoldRange {
            start_line: 0,
            end_line: 3,
        }];
        assert_eq!(folded.max_scroll_start(false, 0), (0, 0));
    }

    #[test]
    fn fold_line_indent_matches_core_scanner() {
        assert_eq!(fold_line_indent("    code"), Some(4));
        assert_eq!(fold_line_indent("\tcode"), Some(4));
        assert_eq!(fold_line_indent("  \t x"), Some(7));
        assert_eq!(fold_line_indent("plain"), Some(0));
        assert_eq!(fold_line_indent("   "), None);
        assert_eq!(fold_line_indent("\t\r"), None);
    }

    #[test]
    fn longest_cache_follows_single_line_edits() {
        let mut doc = document("short\nlongest line\nx");
        // Typing on a line that is not the longest keeps the cache valid.
        apply(&mut doc, 5..5, "x");
        assert_eq!(
            doc.shared().longest_cache,
            Some((doc.history().revision(), 12))
        );
        // Growing line 0 past the old maximum updates it in place.
        apply(&mut doc, 6..6, "1234567");
        assert_eq!(doc.buffer().line(0), "shortx1234567");
        assert_eq!(
            doc.shared().longest_cache,
            Some((doc.history().revision(), 13))
        );
        // Shrinking the longest line drops the cache so the next scan
        // re-derives the true maximum.
        apply(&mut doc, 12..13, "");
        assert_eq!(doc.buffer().line(0), "shortx123456");
        assert_eq!(doc.shared().longest_cache, None);
    }

    #[test]
    fn folds_stay_valid_for_mid_line_edits_only() {
        let mut doc = document("fn a() {\n  x\n}");
        // Typing inside a line cannot change any indent or blankness.
        apply(&mut doc, 12..12, "y");
        assert_eq!(doc.folds_revision, Some(doc.history().revision()));
        // Changing a line's leading whitespace changes the fold shape.
        apply(&mut doc, 9..9, "  ");
        assert_ne!(doc.folds_revision, Some(doc.history().revision()));
        // A newline can split or join blocks, so folds are recomputed too.
        let mut doc = document("fn a() {\n  x\n}");
        apply(&mut doc, 12..12, "\n");
        assert_ne!(doc.folds_revision, Some(doc.history().revision()));
    }

    #[test]
    fn duplicate_view_shares_text_and_history_but_not_view_state() {
        let mut source = Document::blank("t".to_string());
        let view = source.duplicate_view();
        let before = source.selection;
        let change = edit::replace(&mut source.buffer_mut(), 0..0, "shared");
        let after = Selection::caret(change.end());
        source
            .history_mut()
            .record(change, EditKind::Other, before, after);
        source.selection = after;
        source.scroll_line = 7;
        assert_eq!(view.buffer().to_string(), "shared");
        assert_eq!(view.history().revision(), source.history().revision());
        assert_ne!(view.selection, source.selection);
        assert_ne!(view.scroll_line, source.scroll_line);
        // Undo through the shared history reaches both views.
        let selection = {
            let mut shared = view.shared_mut();
            let SharedFile {
                history, buffer, ..
            } = &mut *shared;
            history.undo(buffer)
        };
        assert!(selection.is_some());
        assert_eq!(source.buffer().to_string(), "");
    }
}

#[cfg(test)]
mod parse_pipeline_tests {
    use super::*;

    fn push_edit(doc: &mut Document, range: Range<usize>, text: &str) {
        let change = edit::replace(&mut doc.buffer_mut(), range, text);
        let info = edit_info(&doc.buffer(), &change);
        let edit = crate::highlight::input_edit(
            info.start_byte,
            info.start_point,
            &info.removed,
            &info.inserted,
        );
        doc.history_mut()
            .record(change, EditKind::Other, doc.selection, doc.selection);
        {
            let mut shared = doc.shared_mut();
            if let Some(tree) = &mut shared.syntax_tree {
                tree.edit(&edit);
                shared.syntax_generation = shared.syntax_generation.wrapping_add(1);
            } else if shared.parse_in_flight {
                shared.pending_tree_edits.push(edit);
            }
        }
        doc.visible_highlights = None;
    }

    #[test]
    fn stale_parse_results_cannot_leak_pending_edits() {
        let text0 = "const a = 1;\nconst b = 2;\n";
        let mut doc = Document::blank("t".to_string());
        {
            let mut shared = doc.shared_mut();
            shared.buffer = TextBuffer::from_string(text0.to_string());
            let (tree, _) = crate::highlight::parse(Language::JavaScript, text0, None);
            shared.syntax_tree = tree;
            shared.parsed_revision = Some(0);
        }

        // A parse of revision 0 is in flight (tree checked out).
        let tree_in_flight = doc.shared_mut().syntax_tree.take();
        let epoch0 = doc.shared().parse_epoch;
        doc.shared_mut().parse_in_flight = true;

        // Undo/reload-like invalidation, then typing while the parse runs.
        doc.invalidate_syntax();
        push_edit(&mut doc, 10..10, "x");
        assert_eq!(doc.shared().pending_tree_edits.len(), 1);

        // The stale result lands: discarded and its pending edits cleared.
        assert!(!doc.apply_parse_result(0, epoch0, tree_in_flight));
        assert!(doc.shared().pending_tree_edits.is_empty());
        assert!(!doc.shared().parse_in_flight);

        // Fresh parse starts at the current revision (no old tree); another
        // edit lands while it runs.
        let text1 = doc.buffer().to_string();
        let epoch1 = doc.shared().parse_epoch;
        let rev1 = doc.history().revision();
        doc.shared_mut().parse_in_flight = true;
        push_edit(&mut doc, 12..12, "y");
        assert_eq!(doc.shared().pending_tree_edits.len(), 1);

        let (tree1, _) = crate::highlight::parse(Language::JavaScript, &text1, None);
        assert!(doc.apply_parse_result(rev1, epoch1, tree1));
        assert!(doc.shared().pending_tree_edits.is_empty());

        // The stored tree had only the later edit applied; reusing it must
        // give the same result as a fresh parse (a leaked old edit would not).
        let text2 = doc.buffer().to_string();
        let (_, reused) = crate::highlight::parse(
            Language::JavaScript,
            &text2,
            doc.shared_mut().syntax_tree.take(),
        );
        let (_, fresh) = crate::highlight::parse(Language::JavaScript, &text2, None);
        assert_eq!(reused, fresh);
    }

    #[test]
    fn exact_parse_result_replaces_spans() {
        let text = "const a = 1;\n";
        let mut doc = Document::blank("t".to_string());
        {
            let mut shared = doc.shared_mut();
            shared.buffer = TextBuffer::from_string(text.to_string());
            shared.language = Language::JavaScript;
            shared.parse_in_flight = true;
        }
        let (tree, _) = crate::highlight::parse(Language::JavaScript, text, None);
        let epoch = doc.shared().parse_epoch;
        assert!(doc.apply_parse_result(0, epoch, tree));
        assert_eq!(doc.shared().parsed_revision, Some(0));
        let range = 0..doc.buffer().byte_len();
        let spans = doc.highlight_spans_for_range(range);
        let (_, expected) = crate::highlight::parse(Language::JavaScript, text, None);
        assert_eq!(*spans, expected);
    }

    #[test]
    fn visible_highlight_cache_keeps_only_the_requested_range() {
        let text = "const a = 1;\nconst b = 2;\n";
        let mut doc = Document::blank("t".to_string());
        {
            let mut shared = doc.shared_mut();
            shared.buffer = TextBuffer::from_string(text.to_string());
            shared.language = Language::JavaScript;
            shared.parse_in_flight = true;
        }
        let (tree, _) = crate::highlight::parse(Language::JavaScript, text, None);
        let epoch = doc.shared().parse_epoch;
        assert!(doc.apply_parse_result(0, epoch, tree));
        let whole = 0..doc.buffer().byte_len();
        let first = doc.highlight_spans_for_range(whole.clone());
        let second = doc.highlight_spans_for_range(whole.clone());
        assert!(
            Arc::ptr_eq(&first, &second),
            "same range should hit the cache"
        );

        let line2_start = text.find("const b").expect("line 2");
        let line2 = line2_start..line2_start + "const b = 2;".len();
        let visible = doc.highlight_spans_for_range(line2.clone());
        assert!(!Arc::ptr_eq(&first, &visible));
        assert!(
            visible
                .iter()
                .all(|span| span.start >= line2.start && span.end <= line2.end),
            "spans outside the queried range: {visible:?}"
        );

        push_edit(&mut doc, 8..9, "9");
        let after_edit = doc.highlight_spans_for_range(whole);
        assert!(
            !Arc::ptr_eq(&first, &after_edit),
            "edits invalidate the cache"
        );
    }

    #[test]
    fn reload_requests_sync_parse_and_parse_result_clears_it() {
        let mut doc = Document::blank("t".to_string());
        {
            let mut shared = doc.shared_mut();
            shared.language = Language::JavaScript;
            let (tree, _) = crate::highlight::parse(Language::JavaScript, "const a = 1;\n", None);
            shared.syntax_tree = tree;
            shared.parsed_revision = Some(0);
        }
        doc.reload_from_text("const b = 2;\n".to_string(), false);
        assert!(doc.shared().sync_parse_needed);
        assert!(doc.shared().syntax_tree.is_none());
        doc.shared_mut().parse_in_flight = true;
        let (tree, _) = crate::highlight::parse(Language::JavaScript, "const b = 2;\n", None);
        let revision = doc.history().revision();
        let epoch = doc.shared().parse_epoch;
        assert!(doc.apply_parse_result(revision, epoch, tree));
        assert!(!doc.shared().sync_parse_needed);
    }
}
