//! Editable editor state: selection, undo history, keyboard commands and the
//! `EntityInputHandler` that receives typed text (including IME commits).
//!
//! The view is just a `div` wrapping [`crate::editor_element::EditorElement`], which
//! does the painting. This keeps all editing logic independent of drawing.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fasditor_core::{
    Change, DirEntryInfo, EditKind, FileError, History, Indent, Language, LoadedText, Selection,
    TextBuffer, Theme, detect_indent, edit, list_dir, movement, normalize_line_endings,
    read_text_file, save_text_file,
};
use gpui::{
    ClipboardItem, Context, EntityInputHandler, FocusHandle, KeyDownEvent, PathPromptOptions,
    ScrollDelta, ScrollEvent, UTF16Selection, Window, prelude::*,
};

use crate::editor_element::EditorElement;
use crate::font::EditorFont;

/// Code font size and line height, per the spec (14 px, whole-pixel 20 px).
pub const FONT_SIZE: f32 = 14.0;
pub const LINE_HEIGHT: f32 = 20.0;
/// Caret bar width.
pub const CARET_WIDTH: f32 = 2.0;
/// Lines kept visible above and below the caret when scrolling it into view.
const SCROLL_MARGIN_LINES: usize = 3;
/// Horizontal padding inside the gutter and between gutter and code.
pub const TEXT_PADDING: f32 = 8.0;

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
pub struct Document {
    pub buffer: TextBuffer,
    pub history: History,
    pub selection: Selection,
    /// File this document saves to, or `None` for an untitled tab.
    pub path: Option<PathBuf>,
    /// Tab label: the file name, or "Untitled-1", "Untitled-2", ...
    pub title: String,
    /// Whether the file started with a UTF-8 BOM, so saving restores it exactly.
    pub has_bom: bool,
    /// Indentation style detected when the file opened; Tab uses it.
    pub indent: Indent,
    /// Language detected from the file extension; drives syntax highlighting.
    pub language: Language,
    /// UTF-16 range of an in-progress IME composition, when the platform marks one.
    pub marked_utf16: Option<Range<usize>>,
    /// First visible line, kept per tab so switching tabs restores the view.
    pub scroll_line: usize,
    /// Horizontal scroll offset in pixels, kept per tab like `scroll_line`.
    pub scroll_x: f32,
    /// True while a background save of this tab is running.
    save_in_flight: bool,
    /// Previous syntax tree, handed to the next background parse so it only
    /// re-analyzes what changed. `None` while a parse is running.
    syntax_tree: Option<tree_sitter::Tree>,
    /// Highlight spans for `parsed_revision`, read by the paint pass.
    pub highlight_spans: Arc<Vec<crate::highlight::Span>>,
    /// Buffer revision the current spans were parsed from.
    parsed_revision: Option<u64>,
    /// Buffer revision the current spans describe. Forward edits adjust the
    /// spans and advance this; undo/redo clear it (spans paint plain until the
    /// next parse).
    spans_revision: Option<u64>,
    /// True while a background parse is running.
    parse_in_flight: bool,
    /// Tree edits made while a parse is running (the tree is checked out
    /// then); applied to the returned tree before the next parse.
    pending_tree_edits: Vec<tree_sitter::InputEdit>,
}

impl Document {
    fn blank(title: String) -> Document {
        Document {
            buffer: TextBuffer::from_string(String::new()),
            history: History::new(),
            selection: Selection::caret(0),
            path: None,
            title,
            has_bom: false,
            indent: Indent::Spaces(4),
            language: Language::PlainText,
            marked_utf16: None,
            scroll_line: 0,
            scroll_x: 0.0,
            save_in_flight: false,
            syntax_tree: None,
            highlight_spans: Arc::new(Vec::new()),
            parsed_revision: None,
            spans_revision: None,
            parse_in_flight: false,
            pending_tree_edits: Vec::new(),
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
struct TreeNode {
    path: PathBuf,
    name: String,
    is_dir: bool,
    expanded: bool,
    children: Option<Vec<TreeNode>>,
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

/// Immutable copy of what the paint pass needs, taken once per frame.
pub struct EditorState {
    pub scroll_line: usize,
    pub scroll_x: f32,
}

pub struct Editor {
    tabs: Vec<Tab>,
    /// Index into `tabs`; meaningless when `tabs` is empty.
    active: usize,
    next_tab_id: u64,
    pub focus_handle: FocusHandle,
    /// The embedded editor font and its measured monospace advance.
    pub font: EditorFont,
    /// Active theme; the paint pass reads its UI colors each frame.
    pub theme: Arc<Theme>,
    /// Viewport size in logical pixels, refreshed every paint.
    pub viewport: (f32, f32),
    /// Shaped-line cache for the visible lines, keyed by text hash + font size.
    pub line_cache: std::collections::HashMap<u64, gpui::ShapedLine>,
    /// Last title pushed to the window, so the platform call happens only
    /// when the title actually changes.
    title_cache: Option<String>,
    /// Sidebar: project folder root and its lazily loaded tree.
    project_root: Option<PathBuf>,
    tree_roots: Vec<TreeNode>,
    /// Whether the root listing has arrived (`tree_roots` is meaningful).
    tree_loaded: bool,
    /// Highlighted sidebar row; also decides the target folder for new items.
    selected_path: Option<PathBuf>,
    sidebar_visible: bool,
    sidebar_width: f32,
    divider_dragging: bool,
    /// Anchor char index while a mouse drag extends the selection.
    drag_anchor: Option<usize>,
}

impl Editor {
    pub fn new(
        path: Option<PathBuf>,
        font: EditorFont,
        theme: Arc<Theme>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut editor = Self {
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            focus_handle,
            font,
            theme,
            viewport: (0.0, 0.0),
            line_cache: std::collections::HashMap::new(),
            title_cache: None,
            project_root: None,
            tree_roots: Vec::new(),
            tree_loaded: false,
            selected_path: None,
            sidebar_visible: true,
            sidebar_width: 240.0,
            divider_dragging: false,
            drag_anchor: None,
        };
        if let Some(path) = path {
            editor.open_path(path, cx);
        }
        editor
    }

    /// Open `path` in a tab, or activate its existing tab when it is already
    /// open (a file lives in only one tab). The new tab becomes active.
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_deref() == Some(path.as_path()))
        {
            self.activate_tab(index, cx);
            return;
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab {
            id,
            path: Some(path.clone()),
            state: TabState::Loading,
        });
        self.active = self.tabs.len() - 1;
        load_in_background(path, id, cx);
        cx.notify();
    }

    /// Open a new untitled tab and activate it.
    fn new_untitled(&mut self, cx: &mut Context<Self>) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let title = self.untitled_title();
        self.tabs.push(Tab {
            id,
            path: None,
            state: TabState::Ready(Box::new(Document::blank(title))),
        });
        self.active = self.tabs.len() - 1;
        self.title_cache = None;
        self.scroll_caret_into_view();
        cx.notify();
    }

    fn untitled_title(&self) -> String {
        let taken: Vec<&str> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.state {
                TabState::Ready(document) => Some(document.title.as_str()),
                _ => None,
            })
            .collect();
        let mut n = 1;
        loop {
            let candidate = format!("Untitled-{n}");
            if !taken.contains(&candidate.as_str()) {
                return candidate;
            }
            n += 1;
        }
    }

    fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || index == self.active {
            return;
        }
        self.active = index;
        self.title_cache = None;
        self.scroll_caret_into_view();
        cx.notify();
    }

    /// Close a tab. A modified tab refuses to close until the prompt bar can
    /// confirm (later M2 step) — user data is never silently discarded.
    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let modified = match self.tabs.get(index).map(|tab| &tab.state) {
            Some(TabState::Ready(document)) => document.history.is_modified(),
            _ => false,
        };
        if modified || index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            self.active = self.active.min(self.tabs.len() - 1);
        }
        self.title_cache = None;
        self.scroll_caret_into_view();
        cx.notify();
    }

    fn cycle_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 {
            return;
        }
        let len = self.tabs.len() as isize;
        let next = (self.active as isize + step).rem_euclid(len) as usize;
        self.activate_tab(next, cx);
    }

    fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut Document> {
        self.tabs.iter_mut().find_map(|tab| match &mut tab.state {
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
        self.sidebar_visible = true;
        self.load_tree_level(None, cx);
        cx.notify();
    }

    /// Clear the sidebar (Close Folder). Tabs stay open.
    fn close_folder(&mut self, cx: &mut Context<Self>) {
        self.project_root = None;
        self.tree_roots = Vec::new();
        self.tree_loaded = false;
        self.selected_path = None;
        cx.notify();
    }

    /// List one directory level off the UI thread (`None` = project root).
    fn load_tree_level(&mut self, parent: Option<PathBuf>, cx: &mut Context<Self>) {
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
        let nodes: Vec<TreeNode> = entries
            .into_iter()
            .map(|entry| TreeNode {
                path: entry.path,
                name: entry.name,
                is_dir: entry.is_dir,
                expanded: false,
                children: None,
            })
            .collect();
        match parent {
            None => {
                self.tree_roots = nodes;
                self.tree_loaded = true;
            }
            Some(parent) => {
                if let Some(node) = find_node_mut(&mut self.tree_roots, &parent) {
                    node.children = Some(nodes);
                }
            }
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
        cx.notify();
    }

    fn collapse_all_folders(&mut self, cx: &mut Context<Self>) {
        collapse_all(&mut self.tree_roots);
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

    /// Advance width of one character in the loaded editor font.
    pub fn advance(&self) -> f32 {
        self.font.advance
    }

    /// Width of the line-number gutter for the current line count.
    pub fn gutter_width(&self, line_count: usize) -> f32 {
        let digits = line_count.to_string().len().max(2);
        digits as f32 * self.advance() + TEXT_PADDING * 2.0
    }

    pub fn document(&self) -> Option<&Document> {
        match self.tabs.get(self.active).map(|tab| &tab.state) {
            Some(TabState::Ready(document)) => Some(document),
            _ => None,
        }
    }

    fn document_mut(&mut self) -> Option<&mut Document> {
        let active = self.active;
        match self.tabs.get_mut(active).map(|tab| &mut tab.state) {
            Some(TabState::Ready(document)) => Some(document),
            _ => None,
        }
    }

    /// What the paint pass should draw. `Ready` carries the document by reference.
    pub fn state(&self) -> EditorStateView<'_> {
        let Some(tab) = self.tabs.get(self.active) else {
            return EditorStateView::Hint;
        };
        match &tab.state {
            TabState::Loading => EditorStateView::Loading,
            TabState::Error { path, error } => EditorStateView::Error { path, error },
            TabState::Ready(document) => {
                let state = EditorState {
                    scroll_line: document.scroll_line,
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
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) else {
            return; // Tab closed while loading; drop the result.
        };
        tab.state = match result {
            Ok(loaded) => {
                let indent = detect_indent(&loaded.text);
                let language = Language::from_extension(
                    path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                );
                let title = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                let mut document = Document::blank(title);
                document.buffer = TextBuffer::from_string(loaded.text);
                document.path = Some(path);
                document.has_bom = loaded.has_bom;
                document.indent = indent;
                document.language = language;
                TabState::Ready(Box::new(document))
            }
            Err(error) => TabState::Error { path, error },
        };
        cx.notify();
    }

    fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        let before = document.selection;
        if let Some(change) = edit::insert(&mut document.buffer, before, text) {
            let kind = if text.chars().count() == 1 {
                EditKind::Typing
            } else {
                EditKind::Other
            };
            let after = Selection::caret(change.end());
            let edit_info = edit_info(&document.buffer, &change);
            document.history.record(change, kind, before, after);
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
        let change = edit::insert_newline(&mut document.buffer, before);
        let after = Selection::caret(change.end());
        let edit_info = edit_info(&document.buffer, &change);
        document
            .history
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
        let text = document.buffer.slice(document.selection.range());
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
            .map(|document| document.buffer.line_ending())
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
        let result = if unindent {
            edit::unindent(&mut document.buffer, before, document.indent)
        } else {
            Some(edit::indent(&mut document.buffer, before, document.indent))
        };
        if let Some((change, after)) = result {
            let edit_info = edit_info(&document.buffer, &change);
            document
                .history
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
        let change = match (word, forward) {
            (false, false) => edit::backspace(&mut document.buffer, before),
            (false, true) => edit::delete(&mut document.buffer, before),
            (true, false) => edit::delete_word_left(&mut document.buffer, before),
            (true, true) => edit::delete_word_right(&mut document.buffer, before),
        };
        if let Some(change) = change {
            let kind = match (word, forward) {
                (false, false) => EditKind::Backspace,
                (false, true) => EditKind::Delete,
                _ => EditKind::Other,
            };
            let after = Selection::caret(change.range.start);
            let edit_info = edit_info(&document.buffer, &change);
            document.history.record(change, kind, before, after);
            document.selection = after;
            self.note_edit(&edit_info);
        }
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        if let Some(selection) = document.history.undo(&mut document.buffer) {
            document.selection = selection;
            document.marked_utf16 = None;
            cx.notify();
        }
        // Span adjustment only tracks forward edits; undo drops to plain
        // until the background reparse lands.
        document.spans_revision = None;
        document.syntax_tree = None;
        document.pending_tree_edits.clear();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        if let Some(selection) = document.history.redo(&mut document.buffer) {
            document.selection = selection;
            document.marked_utf16 = None;
            cx.notify();
        }
        document.spans_revision = None;
        document.syntax_tree = None;
        document.pending_tree_edits.clear();
    }

    /// Save the active document to its file in the background, so the UI thread
    /// never blocks on disk. Untitled documents have nowhere to save yet
    /// (Save As is a later milestone), so they are left untouched.
    fn save_document(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        if document.save_in_flight {
            return;
        }
        let Some(path) = document.path.clone() else {
            return;
        };
        let text = document.buffer.to_string();
        let has_bom = document.has_bom;
        let tab_id = self.tabs[self.active].id;
        if let Some(document) = self.document_mut() {
            document.save_in_flight = true;
        }

        cx.spawn(async move |this, cx| {
            let written = text.clone();
            let result = cx
                .background_spawn(async move { save_text_file(&path, &written, has_bom) })
                .await;
            this.update(cx, |view, cx| {
                view.apply_save_result(tab_id, text, result, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Fold a finished background save back into its tab. The saved marker
    /// only advances when the buffer still holds exactly what was written, so
    /// typing during the save keeps the document marked modified. A failed save
    /// leaves the modified flag set and logs the technical detail; the short
    /// user-facing message arrives with the M3 status bar.
    fn apply_save_result(
        &mut self,
        tab_id: u64,
        saved_text: String,
        result: Result<(), FileError>,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.tab_by_id_mut(tab_id) else {
            return; // Tab closed while saving; the write already landed.
        };
        document.save_in_flight = false;
        match result {
            Ok(()) => {
                if document.buffer.to_string() == saved_text {
                    document.history.mark_saved();
                }
            }
            Err(error) => {
                let path = document
                    .path
                    .as_deref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                eprintln!("Fasditor: could not save {path}: {error}");
            }
        }
        cx.notify();
    }

    /// Start a background syntax parse for the active tab when its buffer
    /// revision has moved past the last parsed one. Called from every render —
    /// renders only happen after edits or a finished parse, so this never polls.
    fn maybe_reparse(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document() else {
            return;
        };
        if document.parse_in_flight || !crate::highlight::is_enabled(document.language) {
            return;
        }
        let revision = document.history.revision();
        if document.parsed_revision == Some(revision) {
            return;
        }
        let language = document.language;
        let text = document.buffer.to_string();
        let tab_id = self.tabs[self.active].id;
        let Some(document) = self.document_mut() else {
            return;
        };
        let tree = document.syntax_tree.take();
        document.parse_in_flight = true;
        cx.spawn(async move |this, cx| {
            let (tree, spans) = cx
                .background_spawn(async move { crate::highlight::parse(language, &text, tree) })
                .await;
            this.update(cx, |view, cx| {
                view.apply_parse(tab_id, revision, tree, spans, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Fold a finished parse back into its tab. Spans from a superseded
    /// revision are kept only as adjusted approximations (the newer text
    /// re-parses on the next render); the tree is kept either way as the
    /// incremental base.
    fn apply_parse(
        &mut self,
        tab_id: u64,
        revision: u64,
        tree: Option<tree_sitter::Tree>,
        spans: Vec<crate::highlight::Span>,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.tab_by_id_mut(tab_id) else {
            return; // Tab closed while parsing; drop the result.
        };
        document.parse_in_flight = false;
        document.syntax_tree = tree;
        // Edits made while this parse was running could not be applied to the
        // checked-out tree; apply them now so the stored tree matches the
        // current text before it is reused.
        let queued = std::mem::take(&mut document.pending_tree_edits);
        if let Some(stored) = &mut document.syntax_tree {
            for edit in &queued {
                stored.edit(edit);
            }
        }
        // Fold those edits into the returned spans too, so colours appear
        // even when the parse finished behind the buffer. `parsed_revision`
        // only advances when the parse was exact; otherwise the next render
        // re-parses (the folded spans are a close approximation until then).
        let mut adjusted = spans;
        for edit in &queued {
            adjusted = crate::highlight::adjust_spans(
                &adjusted,
                edit.start_byte,
                edit.old_end_byte - edit.start_byte,
                edit.new_end_byte - edit.start_byte,
            );
        }
        document.highlight_spans = Arc::new(adjusted);
        let current = document.history.revision();
        if current == revision {
            document.parsed_revision = Some(revision);
        }
        document.spans_revision = Some(current);
        cx.notify();
    }

    /// Highlight spans valid for the active tab's current buffer text, or
    /// empty ones when they do not describe it. Forward edits keep spans
    /// adjusted (see `note_edit`), so they stay valid while typing; undo/redo
    /// invalidate them until the next parse.
    pub fn highlight_spans_if_current(&self) -> Arc<Vec<crate::highlight::Span>> {
        let Some(document) = self.document() else {
            return Arc::new(Vec::new());
        };
        if document.spans_revision == Some(document.history.revision()) {
            document.highlight_spans.clone()
        } else {
            Arc::new(Vec::new())
        }
    }

    /// Keep highlight spans describing the buffer after a forward edit: shift
    /// the spans after the edit, drop the ones it touched. `start_byte` is the
    /// edit's byte offset in the new text (identical before the edit, since
    /// the prefix is unchanged). The adjusted spans stay the painted ones
    /// until the background reparse replaces them.
    fn note_edit(&mut self, info: &EditInfo) {
        // Keep the kept tree in sync: tree-sitter requires every edit since
        // the tree was parsed to be applied with `Tree::edit` before the tree
        // is reused, or the next parse reuses stale structure and highlight
        // spans come back at pre-edit offsets. Edits made while a parse is
        // running (tree checked out) are queued and applied on its return.
        let edit = crate::highlight::input_edit(
            info.start_byte,
            info.start_point,
            &info.removed,
            &info.inserted,
        );
        let Some(document) = self.document_mut() else {
            return;
        };
        if let Some(tree) = &mut document.syntax_tree {
            tree.edit(&edit);
        } else if document.parse_in_flight {
            document.pending_tree_edits.push(edit);
        }

        if !document.highlight_spans.is_empty() {
            let adjusted = crate::highlight::adjust_spans(
                &document.highlight_spans,
                info.start_byte,
                info.removed.len(),
                info.inserted.len(),
            );
            document.highlight_spans = Arc::new(adjusted);
        }
        document.spans_revision = Some(document.history.revision());
    }

    fn move_selection(&mut self, next: Selection, cx: &mut Context<Self>) {
        let Some(document) = self.document_mut() else {
            return;
        };
        if document.selection != next {
            document.history.break_coalescing();
            document.selection = next;
            cx.notify();
        }
    }

    fn viewport_rows(&self) -> usize {
        (self.viewport.1 / LINE_HEIGHT).max(1.0) as usize
    }

    /// Keep the caret visible with a few lines of vertical margin, and in view
    /// horizontally.
    fn scroll_caret_into_view(&mut self) {
        // Vertical first: keep a few lines of margin around the caret.
        let Some((caret_line, caret_col, longest_chars)) = self.document().map(|document| {
            let caret_line = document.buffer.line_of(document.selection.head());
            let content = document.buffer.line_content_bounds(caret_line);
            let caret_col = document.selection.head().saturating_sub(content.start);

            // Longest line among those that would be visible, so the clamp only lets
            // us scroll as far as there is actually content off to the right.
            let visible = self.viewport_rows();
            let last = document.buffer.line_count().saturating_sub(1);
            let mut longest = 0usize;
            for line in document.scroll_line..=(document.scroll_line + visible).min(last) {
                let bounds = document.buffer.line_content_bounds(line);
                longest = longest.max(bounds.end - bounds.start);
            }
            (caret_line, caret_col, longest)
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
        }

        self.reclamp_horizontal(caret_line, caret_col, longest_chars);
    }

    /// Clamp the current `scroll_x` and, only if the caret falls outside the text
    /// viewport, move it just far enough with ~3 chars of margin.
    fn reclamp_horizontal(&mut self, caret_line: usize, caret_col: usize, longest_chars: usize) {
        let Some((gutter, current_x)) = self.document().map(|document| {
            (
                self.gutter_width(document.buffer.line_count()),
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

    /// `(caret column, longest visible line length in chars, caret line)`.
    fn caret_and_longest(&self) -> Option<(usize, usize, usize)> {
        let document = self.document()?;
        let caret_line = document.buffer.line_of(document.selection.head());
        let content = document.buffer.line_content_bounds(caret_line);
        let caret_col = document.selection.head().saturating_sub(content.start);
        let visible = self.viewport_rows();
        let last = document.buffer.line_count().saturating_sub(1);
        let mut longest = 0usize;
        for line in document.scroll_line..=(document.scroll_line + visible).min(last) {
            let bounds = document.buffer.line_content_bounds(line);
            longest = longest.max(bounds.end - bounds.start);
        }
        Some((caret_col, longest, caret_line))
    }

    /// Re-clamp after a resize so no dead space is left on the left edge.
    pub fn on_resize(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
        if let Some(caret_line) = self
            .document()
            .map(|document| document.buffer.line_of(document.selection.head()))
        {
            let (caret_col, longest) = self
                .document()
                .map(|document| {
                    let content = document.buffer.line_content_bounds(caret_line);
                    let caret_col = document.selection.head().saturating_sub(content.start);
                    let visible = self.viewport_rows();
                    let last = document.buffer.line_count().saturating_sub(1);
                    let mut longest = 0usize;
                    for line in document.scroll_line..=(document.scroll_line + visible).min(last) {
                        let bounds = document.buffer.line_content_bounds(line);
                        longest = longest.max(bounds.end - bounds.start);
                    }
                    (caret_col, longest)
                })
                .unwrap_or((0, 0));
            self.reclamp_horizontal(caret_line, caret_col, longest);
        }
    }

    /// Handle one key press. Returns true when the key was consumed.
    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let extend = event.keystroke.modifiers.shift;
        let control = event.keystroke.modifiers.control;
        let key = event.keystroke.key.as_str();
        // Tab management comes first: it must work with no document ready
        // (empty window, or the active tab still loading).
        match (key, control) {
            ("n", true) if !extend => {
                self.new_untitled(cx);
                return true;
            }
            ("b", true) if !extend => {
                self.sidebar_visible = !self.sidebar_visible;
                cx.notify();
                return true;
            }
            ("o", true) if extend => {
                self.prompt_open_folder(cx);
                return true;
            }
            ("o", true) => {
                self.prompt_open_file(cx);
                return true;
            }
            ("w", true) if extend => {
                self.close_folder(cx);
                return true;
            }
            ("w", true) => {
                let active = self.active;
                self.close_tab(active, cx);
                return true;
            }
            ("tab", true) => {
                self.cycle_tab(if extend { -1 } else { 1 }, cx);
                return true;
            }
            _ => {}
        }
        let Some(document) = self.document() else {
            return false;
        };
        let buffer = &document.buffer;
        let selection = document.selection;
        let rows = self.viewport_rows();

        let next = match (key, control) {
            ("left", false) => movement::left(buffer, selection, extend),
            ("right", false) => movement::right(buffer, selection, extend),
            ("left", true) => movement::word_left(buffer, selection, extend),
            ("right", true) => movement::word_right(buffer, selection, extend),
            ("up", _) => movement::up(buffer, selection, extend),
            ("down", _) => movement::down(buffer, selection, extend),
            ("pageup", _) => movement::page_up(buffer, selection, extend, rows.saturating_sub(1)),
            ("pagedown", _) => {
                movement::page_down(buffer, selection, extend, rows.saturating_sub(1))
            }
            ("home", false) => movement::line_start(buffer, selection, extend),
            ("end", false) => movement::line_end(buffer, selection, extend),
            ("home", true) => movement::document_start(buffer, selection, extend),
            ("end", true) => movement::document_end(buffer, selection, extend),
            ("a", true) => movement::select_all(buffer, selection, extend),
            _ => {
                let mut consumed = true;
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
                    _ => consumed = false,
                }
                if consumed {
                    self.scroll_caret_into_view();
                }
                return consumed;
            }
        };
        self.move_selection(next, cx);
        self.scroll_caret_into_view();
        true
    }

    /// Convert a char offset to a UTF-16 offset (O(log n) on the rope).
    fn char_to_utf16(&self, offset: usize) -> usize {
        match self.document() {
            Some(document) => document.buffer.char_to_utf16(offset),
            None => offset,
        }
    }

    /// Convert a UTF-16 offset back to a char offset, clamped to the buffer.
    fn utf16_to_char(&self, offset: usize) -> usize {
        match self.document() {
            Some(document) => document.buffer.utf16_to_char(offset),
            None => offset,
        }
    }

    /// Scroll from a wheel event: vertical normally, horizontal with Shift or a
    /// horizontal wheel. Works while the caret stays put.
    ///
    /// GPUI/Windows sign convention: a positive delta means the wheel turned
    /// up/forward (vertical) — the view must move up, i.e. the scroll offset
    /// decreases. Both axes are therefore subtracted below.
    fn scroll_wheel(&mut self, delta: ScrollDelta, shift: bool, cx: &mut Context<Self>) {
        let (dx, dy) = match delta {
            ScrollDelta::Lines(point) => (point.x, point.y),
            ScrollDelta::Pixels(point) => (
                f32::from(point.x) / LINE_HEIGHT,
                f32::from(point.y) / LINE_HEIGHT,
            ),
        };
        // A horizontal delta, or Shift held on a vertical wheel, scrolls sideways.
        let advance = self.advance();
        let width = self.viewport.0;
        let horizontal = if shift { dy } else { dx };
        if horizontal != 0.0 {
            let text_x0 = self
                .gutter_width(self.document().map(|d| d.buffer.line_count()).unwrap_or(1))
                + TEXT_PADDING;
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

        // Vertical scrolling moves whole lines, clamped to the buffer.
        let vertical = if shift { 0.0 } else { dy };
        if vertical != 0.0
            && let Some(document) = self.document_mut()
        {
            let last = document.buffer.line_count().saturating_sub(1);
            let next = (document.scroll_line as f32 - vertical).clamp(0.0, last as f32) as usize;
            document.scroll_line = next;
        }
        cx.notify();
    }

    /// Window-space origin of the editor element: right of the sidebar and
    /// its divider, below the tab strip. The layout is ours, so the origin
    /// is known exactly without storing paint bounds.
    fn editor_origin(&self) -> (f32, f32) {
        let x = if self.sidebar_visible {
            self.sidebar_width + 5.0
        } else {
            0.0
        };
        let y = if self.tabs.is_empty() { 0.0 } else { 30.0 };
        (x, y)
    }

    /// Char index at a window-space point, clamped into the buffer. Mirrors
    /// the paint geometry: gutter + padding, then monospace columns.
    fn point_to_char(&self, point: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let document = self.document()?;
        let (origin_x, origin_y) = self.editor_origin();
        let rel_y = (f32::from(point.y) - origin_y).max(0.0);
        let row = (document.scroll_line + (rel_y / LINE_HEIGHT) as usize)
            .min(document.buffer.line_count().saturating_sub(1));
        let bounds = document.buffer.line_content_bounds(row);
        let text_x0 = self.gutter_width(document.buffer.line_count()) + TEXT_PADDING;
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
        let line = document.buffer.line_of(index);
        let bounds = document.buffer.line_content_bounds(line);
        let chars: Vec<char> = document.buffer.slice(bounds.clone()).chars().collect();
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

    /// Mouse press in the editor area: place the caret (click), select a word
    /// (double-click), or select the line (triple-click). Presses on the
    /// sidebar/tab strip never reach here (region guard) and keep their own
    /// handlers.
    fn mouse_down(&mut self, event: &gpui::MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != gpui::MouseButton::Left {
            return;
        }
        let (origin_x, origin_y) = self.editor_origin();
        if f32::from(event.position.x) < origin_x || f32::from(event.position.y) < origin_y {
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
                        let line = document.buffer.line_of(index);
                        document.buffer.line_content_bounds(line)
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
            document.history.break_coalescing();
            document.selection = selection;
        }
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
            .map(|d| self.gutter_width(d.buffer.line_count()) + TEXT_PADDING)
        else {
            return;
        };
        // GPUI clamps the pointer inside the window, so past-the-right/bottom
        // positions never exceed the viewport size: those edges need a zone
        // (last line / last few columns) instead of an overshoot test. The
        // top/left edges have real overshoot space (tab strip / gutter).
        let dline: isize = if rel_y < 0.0 {
            -(((-rel_y) / LINE_HEIGHT) as isize).max(1)
        } else if rel_y >= self.viewport.1 - LINE_HEIGHT {
            1 + ((rel_y - (self.viewport.1 - LINE_HEIGHT)) / LINE_HEIGHT) as isize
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
        if let Some(document) = self.document_mut() {
            let dline = dline.clamp(-100, 100);
            if dline < 0 {
                document.scroll_line = document.scroll_line.saturating_sub((-dline) as usize);
            } else if dline > 0 {
                let last = document.buffer.line_count().saturating_sub(1);
                document.scroll_line = (document.scroll_line + dline as usize).min(last);
            }
            document.scroll_x = (document.scroll_x + dx).max(0.0);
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
    Error {
        path: &'a Path,
        error: &'a LoadError,
    },
    Loading,
    Ready(EditorState, &'a Document),
}

impl Editor {
    /// Window title for the active tab: `• name - Fasditor` while modified.
    fn window_title(&self) -> String {
        match self.document() {
            Some(document) => {
                let marker = if document.history.is_modified() {
                    "• "
                } else {
                    ""
                };
                format!("{marker}{} - Fasditor", document.title)
            }
            None => "Fasditor".to_string(),
        }
    }

    /// The tab strip: one item per tab, active tab joined to the editor
    /// surface. Clicking activates; the × (or the • on a modified tab, which
    /// refuses to close) is the close affordance.
    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let editor_bg = crate::theme::to_rgba(self.theme.ui.editor);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let accent = crate::theme::to_rgba(self.theme.ui.accent);

        let mut strip = gpui::div()
            .id("tab-strip")
            .flex()
            .flex_none()
            .w_full()
            .h(gpui::px(30.0))
            .bg(panel)
            .border_b_1()
            .border_color(border);
        for (index, tab) in self.tabs.iter().enumerate() {
            let (title, modified) = match &tab.state {
                TabState::Ready(document) => {
                    (document.title.clone(), document.history.is_modified())
                }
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
            };
            let is_active = index == self.active;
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
                .text_size(gpui::px(13.0))
                .text_color(if is_active { text } else { muted })
                .on_click(cx.listener(move |this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.activate_tab(index, cx);
                }))
                .child(gpui::SharedString::from(title));
            if modified {
                item = item.child(
                    gpui::div()
                        .flex_none()
                        .text_color(accent)
                        .child(gpui::SharedString::from("•")),
                );
            } else {
                item = item.child(
                    gpui::div()
                        .id(("tab-close", tab.id))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(muted)
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, cx);
                        }))
                        .child(gpui::SharedString::from("×")),
                );
            }
            strip = strip.child(item);
        }
        strip
    }

    /// The sidebar: header (project name, collapse-all button) over the lazy
    /// file tree. Rows beyond the window height clip for now; tree scrolling
    /// arrives with the M3 chrome pass.
    fn sidebar_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = crate::theme::to_rgba(self.theme.ui.panel);
        let border = crate::theme::to_rgba(self.theme.ui.border);
        let text = crate::theme::to_rgba(self.theme.ui.text);
        let muted = crate::theme::to_rgba(self.theme.ui.text_muted);
        let selected_bg = crate::theme::to_rgba(self.theme.ui.selected);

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
            .bg(panel)
            .border_r_1()
            .border_color(border)
            .child(
                gpui::div()
                    .flex_none()
                    .h(gpui::px(30.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .border_b_1()
                    .border_color(border)
                    .text_size(gpui::px(12.0))
                    .text_color(text)
                    .child(gpui::SharedString::from(header_title))
                    .child(
                        gpui::div()
                            .id("collapse-all")
                            .flex_none()
                            .px_1()
                            .cursor_pointer()
                            .text_color(muted)
                            .on_click(cx.listener(|this, _event, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.collapse_all_folders(cx);
                            }))
                            .child(gpui::SharedString::from("Collapse")),
                    ),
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
        let mut list = gpui::div().flex().flex_col().flex_none();
        for (index, (node, depth)) in rows.into_iter().enumerate() {
            let is_selected = self.selected_path.as_deref() == Some(node.path.as_path());
            let arrow = match (node.is_dir, node.expanded) {
                (true, true) => "▾",
                (true, false) => "▸",
                (false, _) => " ",
            };
            let path = node.path.clone();
            let is_dir = node.is_dir;
            let row = gpui::div()
                .id(("tree-row", index))
                .flex()
                .items_center()
                .flex_none()
                .h(gpui::px(24.0))
                .pl(gpui::px(6.0 + depth as f32 * 14.0))
                .pr_2()
                .cursor_pointer()
                .bg(if is_selected { selected_bg } else { panel })
                .text_size(gpui::px(13.0))
                .text_color(text)
                .on_click(cx.listener(move |this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.click_node(path.clone(), is_dir, cx);
                }))
                .child(
                    gpui::div()
                        .flex_none()
                        .w(gpui::px(14.0))
                        .text_color(muted)
                        .child(gpui::SharedString::from(arrow)),
                )
                .child(gpui::SharedString::from(node.name.clone()));
            list = list.child(row);
        }
        sidebar.child(list)
    }

    /// The 5 px drag handle at the sidebar's right edge (takes no layout
    /// space beyond its own width). Double-click resets to the default.
    fn divider_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = crate::theme::to_rgba(self.theme.ui.border);
        gpui::div()
            .id("sidebar-divider")
            .flex_none()
            .w(gpui::px(5.0))
            .h_full()
            .bg(border)
            .cursor_pointer()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        this.sidebar_width = 240.0;
                        this.divider_dragging = false;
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
        let max = (self.viewport.0 / 2.0).clamp(160.0, 600.0);
        self.sidebar_width = x.clamp(160.0, max);
        cx.notify();
    }

    /// Centered muted one-liner for the empty / loading / error states.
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
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.maybe_reparse(cx);
        // Title follows the active tab. Done here rather than in the parent
        // view because this render is the one that runs on edits.
        let title = self.window_title();
        if self.title_cache.as_deref() != Some(title.as_str()) {
            self.title_cache = Some(title.clone());
            window.set_window_title(&title);
        }

        let entity = cx.entity();
        let mut column = gpui::div().flex_1().flex().flex_col().h_full();
        if !self.tabs.is_empty() {
            column = column.child(self.tab_strip(cx));
        }
        let body = gpui::div().flex_1().size_full();
        column = match self.state() {
            EditorStateView::Ready(_, _) => column.child(body.child(EditorElement::new(entity))),
            EditorStateView::Hint => column.child(body.child(self.message_view(
                "No file open. Ctrl+O opens a file, Ctrl+N a new tab, Ctrl+Shift+O a folder.",
            ))),
            EditorStateView::Loading => column.child(body.child(self.message_view("Loading…"))),
            EditorStateView::Error { path, error } => {
                let message = match error {
                    LoadError::NotUtf8 => format!(
                        "Can't open {}. Only UTF-8 text files are supported.",
                        path.display()
                    ),
                    LoadError::Other(detail) => {
                        format!("Can't open {}. {}", path.display(), detail)
                    }
                };
                column.child(body.child(self.message_view(&message)))
            }
        };

        let mut workspace = gpui::div().flex().flex_1().w_full();
        if self.sidebar_visible {
            workspace = workspace
                .child(self.sidebar_view(cx))
                .child(self.divider_view(cx));
        }
        workspace = workspace.child(column);

        gpui::div()
            .id("editor-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event, _window, cx| {
                this.key_down(event, cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                let shift = event.modifiers.shift;
                this.scroll_wheel(event.delta, shift, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    this.mouse_down(event, cx);
                }),
            )
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, _window, cx| {
                    let x = f32::from(event.position.x);
                    this.divider_move(x, cx);
                    this.mouse_drag(event.position, cx);
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    let was_dragging = this.divider_dragging || this.drag_anchor.is_some();
                    this.divider_dragging = false;
                    this.drag_anchor = None;
                    if was_dragging {
                        cx.notify();
                    }
                }),
            )
            .child(workspace)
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
        let start = self.utf16_to_char(range_utf16.start);
        let end = self.utf16_to_char(range_utf16.end).max(start);
        adjusted_range.replace(range_utf16);
        self.document()
            .map(|document| document.buffer.slice(start..end))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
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
        self.document()?.marked_utf16.clone()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(document) = self.document_mut() {
            document.marked_utf16 = None;
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let change = edit::replace(&mut document.buffer, start..end, new_text);
        let head = start + new_text.chars().count();
        let after = Selection::caret(head);
        let edit_info = edit_info(&document.buffer, &change);
        document.selection = after;
        // Each composition update is its own step, so undo never leaves a gap.
        document
            .history
            .record(change, EditKind::Other, before, after);
        document.marked_utf16 = if new_text.is_empty() {
            None
        } else {
            let start16 = document.buffer.char_to_utf16(start);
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

/// Map a core file error onto what the loading screen shows. The not-UTF-8 case
/// keeps its own variant because the message names the file and the rule.
fn load_error_of(error: FileError) -> LoadError {
    match error {
        FileError::NotUtf8 => LoadError::NotUtf8,
        other => LoadError::Other(other.to_string()),
    }
}
