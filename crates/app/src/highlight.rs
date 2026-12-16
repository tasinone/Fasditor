//! Syntax highlighting: parse a document with tree-sitter (on a background
//! thread, incrementally from the previous tree) and turn query captures into
//! byte-range spans keyed by core `SyntaxKey`s. The paint pass turns spans
//! intersecting a visible line into shaped text runs.
//!
//! Only languages whose grammar feature is enabled produce spans; everything
//! else stays plain text.

use fasditor_core::{Language, SyntaxKey};
use tree_sitter::Tree;

/// One highlighted range, in byte offsets into the parsed text.
///
/// The spans the editor holds are sorted by `start` and non-overlapping (see
/// `resolve_overlaps`), so one line can be rendered with a binary search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub key: SyntaxKey,
}

/// Highlight segments for one line: `(byte length, syntax kind)` pairs covering
/// exactly `text`, where `None` is unhighlighted base text. A plain line (no
/// spans) yields an empty vec.
///
/// `spans` must be sorted and non-overlapping (the invariant `parse`
/// establishes and `adjust_spans_in_place` preserves). Span boundaries are
/// clamped down to char boundaries of `text`: spans parsed from a previous
/// revision can land mid-character after an edit, and shaping must never slice
/// there (GPUI panics on it).
pub fn line_runs(
    spans: &[Span],
    text: &str,
    line_start_byte: usize,
) -> Vec<(usize, Option<SyntaxKey>)> {
    let line_end_byte = line_start_byte + text.len();
    let floor_boundary = |absolute: usize| -> usize {
        let mut relative = absolute.saturating_sub(line_start_byte).min(text.len());
        while relative > 0 && !text.is_char_boundary(relative) {
            relative -= 1;
        }
        relative
    };

    // Spans are sorted and disjoint, so the line's spans are a contiguous
    // slice found by binary search: the only span that can start before the
    // line and still reach it is the last one starting at or before the line
    // start. (A bounded lookback missed outer spans like a multi-line
    // template literal whenever inner spans ended before the line.)
    let first = spans
        .partition_point(|span| span.start <= line_start_byte)
        .saturating_sub(1);
    let last = spans
        .partition_point(|span| span.start < line_end_byte)
        .max(first);
    // Pathological lines (a minified whole file on one line) would need
    // shaping hundreds of thousands of runs; leave them plain instead.
    if last - first > 2048 {
        return Vec::new();
    }

    let mut runs = Vec::new();
    let mut cursor = 0usize;
    for span in spans[first..last]
        .iter()
        .filter(|span| span.end > line_start_byte)
    {
        let start = floor_boundary(span.start).max(cursor);
        let end = floor_boundary(span.end);
        if start > cursor {
            runs.push((start - cursor, None));
            cursor = start;
        }
        if end > cursor {
            runs.push((end - cursor, Some(span.key)));
            cursor = end;
        }
    }
    if cursor < text.len() {
        runs.push((text.len() - cursor, None));
    }
    if runs.len() == 1 && runs[0].1.is_none() {
        runs.clear();
    }
    runs
}

/// Shift highlight spans through one edit, so colours follow the text until
/// the next parse replaces them.
///
/// The edit replaced bytes `[edit_start, edit_start + removed_len)` of the old
/// text with `inserted_len` new bytes. Boundary offsets map through the edit
/// (`x <= edit_start` stays, `edit_start < x <= old_end` lands at the end of
/// the inserted text, later offsets shift by the length delta), so a token
/// that contains the edit keeps its colour instead of dragging every line of a
/// multi-line string or template through plain text and back on each key. A
/// span the edit collapses entirely is dropped; the sort order and
/// non-overlapping invariant survive because the mapping is monotonic.
pub fn adjust_spans_in_place(
    spans: &mut Vec<Span>,
    edit_start: usize,
    removed_len: usize,
    inserted_len: usize,
) {
    let old_end = edit_start + removed_len;
    let inserted_end = edit_start + inserted_len;
    let delta = inserted_len as isize - removed_len as isize;
    let map = |offset: usize| -> usize {
        if offset <= edit_start {
            offset
        } else if offset <= old_end {
            inserted_end
        } else {
            (offset as isize + delta).max(0) as usize
        }
    };
    let mut kept = 0usize;
    for index in 0..spans.len() {
        let span = spans[index];
        let start = map(span.start);
        let end = map(span.end);
        if end > start {
            spans[kept] = Span {
                start,
                end,
                key: span.key,
            };
            kept += 1;
        }
    }
    spans.truncate(kept);
}

/// Build the tree-sitter edit describing one buffer change, for `Tree::edit`.
///
/// The kept tree from the previous parse must be edited this way before it is
/// handed to the next parse; otherwise the parser reuses stale structure and
/// spans come back at pre-edit offsets. `start_point` is the edit's position
/// in the old text (the prefix before an edit is unchanged, so it is the same
/// in the new text).
pub fn input_edit(
    start_byte: usize,
    start_point: tree_sitter::Point,
    removed: &str,
    inserted: &str,
) -> tree_sitter::InputEdit {
    fn end_point(start: tree_sitter::Point, changed: &str) -> tree_sitter::Point {
        match changed.rfind('\n') {
            Some(index) => tree_sitter::Point {
                row: start.row + changed.matches('\n').count(),
                column: changed.len() - index - 1,
            },
            None => tree_sitter::Point {
                row: start.row,
                column: start.column + changed.len(),
            },
        }
    }
    tree_sitter::InputEdit {
        start_byte,
        old_end_byte: start_byte + removed.len(),
        new_end_byte: start_byte + inserted.len(),
        start_position: start_point,
        old_end_position: end_point(start_point, removed),
        new_end_position: end_point(start_point, inserted),
    }
}

/// Whether highlighting is available for `language` in this build.
pub fn is_enabled(language: Language) -> bool {
    match language {
        #[cfg(feature = "lang-html")]
        Language::Html => true,
        #[cfg(feature = "lang-css")]
        Language::Css => true,
        #[cfg(feature = "lang-javascript")]
        Language::JavaScript => true,
        #[cfg(feature = "lang-typescript")]
        Language::TypeScript => true,
        #[cfg(feature = "lang-typescript")]
        Language::Tsx => true,
        #[cfg(feature = "lang-python")]
        Language::Python => true,
        #[cfg(feature = "lang-xml")]
        Language::Xml => true,
        #[cfg(feature = "lang-php")]
        Language::Php => true,
        #[cfg(feature = "lang-json")]
        Language::Json => true,
        #[cfg(feature = "lang-markdown")]
        Language::Markdown => true,
        _ => false,
    }
}

/// Parse `text` and return the new tree plus its highlight spans, sorted by
/// start and non-overlapping (paint-ready, see `resolve_overlaps`).
///
/// Passing the previous tree makes the parse incremental: only the edited
/// regions are re-analyzed. Runs on whatever thread calls it — the editor
/// calls it from a background task.
pub fn parse(language: Language, text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    let (tree, mut spans) = parse_language(language, text, old_tree);
    if is_enabled(language)
        && let Some(root) = tree.as_ref().map(|tree| tree.root_node())
    {
        let mut errors = Vec::new();
        collect_error_ranges(root, &mut errors);
        if !errors.is_empty() {
            fallback_error_lines(language, text, &errors, &mut spans);
        }
    }
    resolve_overlaps(&mut spans);
    (tree, spans)
}

/// Byte ranges of the outermost ERROR nodes (pruning branches with no error,
/// so valid files cost one `has_error` call at the root).
fn collect_error_ranges(node: tree_sitter::Node<'_>, out: &mut Vec<(usize, usize)>) {
    if !node.has_error() {
        return;
    }
    if node.is_error() {
        if node.end_byte() > node.start_byte() {
            out.push((node.start_byte(), node.end_byte()));
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_error_ranges(child, out);
    }
}

/// Re-highlight lines intersecting an ERROR node as standalone lines and
/// append those spans after the whole-file ones (which keep priority).
/// Incomplete code on one line (`<div class=`, `const x =`) makes
/// tree-sitter's error recovery swallow following lines into a structure
/// whose tokens the query no longer captures, so their colours changed while
/// typing; parsed on their own those lines highlight normally.
fn fallback_error_lines(
    language: Language,
    text: &str,
    errors: &[(usize, usize)],
    out: &mut Vec<Span>,
) {
    const MAX_FALLBACK_LINES: usize = 100;
    let bytes = text.as_bytes();
    let mut extra = Vec::new();
    let mut error_index = 0usize;
    let mut done = 0usize;
    let mut line_start = 0usize;
    loop {
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |offset| line_start + offset);
        let content_end = if line_end > line_start && bytes[line_end - 1] == b'\r' {
            line_end - 1
        } else {
            line_end
        };
        while error_index < errors.len() && errors[error_index].1 <= line_start {
            error_index += 1;
        }
        let intersects = error_index < errors.len()
            && errors[error_index].0 < content_end
            && errors[error_index].1 > line_start;
        if intersects && content_end > line_start && done < MAX_FALLBACK_LINES {
            let line_text = &text[line_start..content_end];
            let (_, local) = parse_language(language, line_text, None);
            for mut span in local {
                span.start += line_start;
                span.end += line_start;
                extra.push(span);
            }
            done += 1;
        }
        if line_end >= text.len() {
            break;
        }
        line_start = line_end + 1;
    }
    if !extra.is_empty() {
        out.extend(extra);
        out.sort_by_key(|span| span.start);
    }
}

/// Dispatch to the language's parser, returning raw spans in query-priority
/// order (higher priority sources first, so they sort first for equal starts).
fn parse_language(
    language: Language,
    text: &str,
    old_tree: Option<Tree>,
) -> (Option<Tree>, Vec<Span>) {
    #[cfg(feature = "lang-html")]
    if language == Language::Html {
        return parse_html(text, old_tree);
    }
    #[cfg(feature = "lang-css")]
    if language == Language::Css {
        return parse_css(text, old_tree);
    }
    #[cfg(feature = "lang-javascript")]
    if language == Language::JavaScript {
        return parse_javascript(text, old_tree);
    }
    #[cfg(feature = "lang-typescript")]
    if language == Language::TypeScript {
        return parse_typescript(text, old_tree);
    }
    #[cfg(feature = "lang-typescript")]
    if language == Language::Tsx {
        return parse_tsx(text, old_tree);
    }
    #[cfg(feature = "lang-python")]
    if language == Language::Python {
        return parse_python(text, old_tree);
    }
    #[cfg(feature = "lang-xml")]
    if language == Language::Xml {
        return parse_xml(text, old_tree);
    }
    #[cfg(feature = "lang-php")]
    if language == Language::Php {
        return parse_php(text, old_tree);
    }
    #[cfg(feature = "lang-json")]
    if language == Language::Json {
        return parse_json(text, old_tree);
    }
    #[cfg(feature = "lang-markdown")]
    if language == Language::Markdown {
        return parse_markdown(text, old_tree);
    }
    let _ = (language, text);
    (old_tree, Vec::new())
}

/// Map a bundled-query capture name (nvim-tree-sitter conventions) to one of
/// our theme's syntax keys. Captures that would paint in the plain text colour
/// return `None` and produce no span, keeping span counts (and per-frame
/// segmentation work) down. Unknown names also return `None`.
#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript",
    feature = "lang-typescript",
    feature = "lang-python",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
fn key_for_capture(name: &str) -> Option<SyntaxKey> {
    Some(match name {
        "comment" => SyntaxKey::Comment,
        "keyword"
        | "keyword.control"
        | "keyword.conditional"
        | "keyword.repeat"
        | "keyword.return"
        | "keyword.import"
        | "keyword.exception"
        | "label"
        | "charset"
        | "import"
        | "keyframes"
        | "media"
        | "supports" => SyntaxKey::Keyword,
        "keyword.operator" | "operator" => SyntaxKey::Operator,
        "string" | "string.special" | "string.escape" | "character" => SyntaxKey::String,
        "string.regex" => SyntaxKey::Regexp,
        "number" | "number.float" => SyntaxKey::Number,
        "constant"
        | "constant.builtin"
        | "constant.character"
        | "boolean"
        | "constant.builtin.boolean"
        | "constant.builtin.null" => SyntaxKey::Constant,
        // Athas paints builtin functions/variables pink (their dedicated
        // builtin roles). Our pink slot is Tag in both shipped themes
        // (#f38ba8 / #d20f39 — the same hexes Athas uses for builtins).
        "function.builtin" | "variable.builtin" => SyntaxKey::Tag,
        "function"
        | "function.call"
        | "function.method"
        | "function.constructor"
        | "method"
        | "method.call" => SyntaxKey::Function,
        "constructor" | "type" | "type.builtin" | "namespace" | "module" => SyntaxKey::Type,
        "property" | "variable.member" => SyntaxKey::Property,
        // Athas's parameter colour (#eba0ac / #e64553) is our Invalid slot in
        // both themes; parameters are the only capture mapped there.
        "variable.parameter" => SyntaxKey::Invalid,
        "tag" => SyntaxKey::Tag,
        "attribute" => SyntaxKey::Attribute,
        // CSS override captures (see parse_css).
        "class" | "id" => SyntaxKey::Type,
        // Markdown captures (block query; see parse_markdown).
        "text.title" => SyntaxKey::Heading,
        "text.literal" => SyntaxKey::String,
        "text.reference" | "text.uri" | "markup.link" => SyntaxKey::Link,
        "text.emphasis" => SyntaxKey::Emphasis,
        "text.strong" => SyntaxKey::Strong,
        "punctuation.delimiter" | "punctuation.special" | "punctuation.bracket" => {
            SyntaxKey::Punctuation
        }
        _ => return None,
    })
}

/// Parse with one grammar and its bundled highlight query, optionally followed
/// by override queries (later sources win). An override span suppresses a
/// lower-priority span over the exact same byte range — the common case for
/// re-colouring one token kind — and the stable sort by start then puts the
/// winning span first for the painter's first-span-wins segmentation.
#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript",
    feature = "lang-typescript",
    feature = "lang-python",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
type QueryCache = std::collections::HashMap<&'static str, std::sync::Arc<Vec<tree_sitter::Query>>>;

#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript",
    feature = "lang-typescript",
    feature = "lang-python",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
static QUERY_CACHE: std::sync::OnceLock<std::sync::Mutex<QueryCache>> = std::sync::OnceLock::new();

/// Compiled queries per grammar/query set, built once per process: `Query::new`
/// is expensive and used to run on every parse (and every error-line fallback
/// parse), so caching it removes that cost from the background thread.
#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript",
    feature = "lang-typescript",
    feature = "lang-python",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
fn queries_for(
    cache_key: &'static str,
    grammar_name: &str,
    language: &tree_sitter::Language,
    sources: &[&str],
) -> std::sync::Arc<Vec<tree_sitter::Query>> {
    let cache = QUERY_CACHE.get_or_init(|| std::sync::Mutex::new(QueryCache::new()));
    if let Ok(guard) = cache.lock()
        && let Some(queries) = guard.get(cache_key)
    {
        return queries.clone();
    }
    let mut compiled = Vec::new();
    for source in sources {
        match tree_sitter::Query::new(language, source) {
            Ok(query) => compiled.push(query),
            Err(error) => {
                eprintln!("Fasditor: {grammar_name} highlight query is invalid: {error}")
            }
        }
    }
    let compiled = std::sync::Arc::new(compiled);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key, compiled.clone());
    }
    compiled
}

/// Parse with one grammar and its bundled highlight query, optionally followed
/// by override queries (later sources win). An override span suppresses a
/// lower-priority span over the exact same byte range — the common case for
/// re-colouring one token kind — and the stable sort by start then puts the
/// winning span first for the painter's first-span-wins segmentation.
#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript",
    feature = "lang-typescript",
    feature = "lang-python",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
fn parse_with_query(
    language: &tree_sitter::Language,
    grammar_name: &str,
    query_sources: &[&str],
    text: &str,
    old_tree: Option<Tree>,
    cache_key: &'static str,
) -> (Option<Tree>, Vec<Span>) {
    // Safety valve: never collect more spans than this per parse.
    const MAX_SPANS: usize = 2_000_000;
    use tree_sitter::{Parser, QueryCursor};

    let mut parser = Parser::new();
    if parser.set_language(language).is_err() {
        eprintln!("Fasditor: {grammar_name} grammar could not be loaded");
        return (old_tree, Vec::new());
    }
    let Some(tree) = parser.parse(text, old_tree.as_ref()) else {
        return (old_tree, Vec::new());
    };
    let root = tree.root_node();
    let mut spans: Vec<Span> = Vec::new();
    let queries = queries_for(cache_key, grammar_name, language, query_sources);
    // Highest priority (last source) first, so its spans claim their ranges.
    for query in queries.iter().rev() {
        let capture_keys: Vec<Option<SyntaxKey>> = query
            .capture_names()
            .iter()
            .map(|name| key_for_capture(name))
            .collect();
        let mut cursor = QueryCursor::new();
        for query_match in cursor.matches(query, root, text.as_bytes()) {
            for capture in query_match.captures {
                if let Some(key) = capture_keys[capture.index as usize] {
                    let span = Span {
                        start: capture.node.start_byte(),
                        end: capture.node.end_byte(),
                        key,
                    };
                    // Empty captures (some grammars emit them) would
                    // only confuse the painter's run segmentation.
                    if span.end > span.start {
                        spans.push(span);
                    }
                    // Safety valve for pathological files: partial
                    // highlights beat a background thread that never ends.
                    if spans.len() >= MAX_SPANS {
                        break;
                    }
                }
            }
            if spans.len() >= MAX_SPANS {
                break;
            }
        }
    }
    spans.sort_by_key(|span| span.start);
    (Some(tree), spans)
}

/// Resolve overlapping captures in place into the spans the painter expects:
/// sorted by start and non-overlapping, with the earlier-starting span winning
/// (and, for equal starts, the higher-priority query that sorted first). A
/// later span keeps only the tail past the span that claimed its bytes — the
/// same result `line_runs` used to compute per line while walking overlaps.
fn resolve_overlaps(spans: &mut Vec<Span>) {
    let mut cursor = 0usize;
    let mut kept = 0usize;
    for index in 0..spans.len() {
        let span = spans[index];
        if span.end <= cursor {
            continue;
        }
        spans[kept] = Span {
            start: span.start.max(cursor),
            end: span.end,
            key: span.key,
        };
        cursor = span.end;
        kept += 1;
    }
    spans.truncate(kept);
}

#[cfg(feature = "lang-html")]
fn parse_html(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    let language = tree_sitter::Language::new(tree_sitter_html::LANGUAGE);
    parse_with_query(
        &language,
        "HTML",
        &[tree_sitter_html::HIGHLIGHTS_QUERY],
        text,
        old_tree,
        "html",
    )
}

#[cfg(feature = "lang-css")]
fn parse_css(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // Overrides matching Athas: function names paint as builtins (pink), and
    // the universal selector as a constant (peach) instead of bundled @tag.
    // Class/id selectors also get their own capture so they can differ from
    // property names (both are @property in the bundled query).
    const OVERRIDE: &str = r#"
        (function_name) @function.builtin
        (universal_selector) @constant
        (class_selector (class_name (identifier) @class))
        (id_selector (id_name) @id)
    "#;
    let language = tree_sitter::Language::new(tree_sitter_css::LANGUAGE);
    parse_with_query(
        &language,
        "CSS",
        &[tree_sitter_css::HIGHLIGHTS_QUERY, OVERRIDE],
        text,
        old_tree,
        "css",
    )
}

#[cfg(feature = "lang-javascript")]
fn parse_javascript(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // Override matching Athas: colour formal parameters (the bundled query
    // leaves them plain) and namespace imports as types.
    const OVERRIDE: &str = r#"
        (formal_parameters
          [
            (identifier) @variable.parameter
            (assignment_pattern left: (identifier) @variable.parameter)
            (rest_pattern (identifier) @variable.parameter)
            (array_pattern (identifier) @variable.parameter)
            (object_pattern
              [
                (pair_pattern value: (identifier) @variable.parameter)
                (shorthand_property_identifier_pattern) @variable.parameter
              ])
          ])
        (arrow_function parameter: (identifier) @variable.parameter)
        (namespace_import (identifier) @namespace)
    "#;
    let language = tree_sitter::Language::new(tree_sitter_javascript::LANGUAGE);
    parse_with_query(
        &language,
        "JavaScript",
        &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            OVERRIDE,
        ],
        text,
        old_tree,
        "js",
    )
}

/// Athas-style TypeScript override (shared by TS and TSX): colour
/// destructured/arrow parameters pink, namespace imports as types, enum
/// members as constants. The JavaScript override covers the rest.
#[cfg(feature = "lang-typescript")]
const TS_OVERRIDE: &str = r#"
    (required_parameter pattern: (rest_pattern (identifier) @variable.parameter))
    (required_parameter pattern: (array_pattern (identifier) @variable.parameter))
    (required_parameter
      pattern: (object_pattern
        [
          (pair_pattern value: (identifier) @variable.parameter)
          (shorthand_property_identifier_pattern) @variable.parameter
        ]))
    (arrow_function parameter: (identifier) @variable.parameter)
    (internal_module name: (identifier) @namespace)
    (enum_body name: (property_identifier) @constant)
"#;

#[cfg(feature = "lang-typescript")]
fn parse_typescript(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // The bundled TS query covers only TS-specific nodes; the JavaScript
    // query underneath supplies the shared syntax (same layering Athas
    // uses). Patterns the TS grammar rejects drop that source alone.
    let language = tree_sitter::Language::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT);
    let mut sources = vec![tree_sitter_typescript::HIGHLIGHTS_QUERY];
    #[cfg(feature = "lang-javascript")]
    sources.insert(0, tree_sitter_javascript::HIGHLIGHT_QUERY);
    sources.push(TS_OVERRIDE);
    parse_with_query(&language, "TypeScript", &sources, text, old_tree, "ts")
}

#[cfg(feature = "lang-typescript")]
fn parse_tsx(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    let language = tree_sitter::Language::new(tree_sitter_typescript::LANGUAGE_TSX);
    let mut sources = vec![tree_sitter_typescript::HIGHLIGHTS_QUERY];
    #[cfg(feature = "lang-javascript")]
    {
        sources.insert(0, tree_sitter_javascript::JSX_HIGHLIGHT_QUERY);
        sources.insert(0, tree_sitter_javascript::HIGHLIGHT_QUERY);
    }
    sources.push(TS_OVERRIDE);
    parse_with_query(&language, "TSX", &sources, text, old_tree, "tsx")
}

#[cfg(feature = "lang-python")]
fn parse_python(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // Override matching Athas: statement keywords as keyword.control
    // (the bundled query leaves some plain), class names as types,
    // imports as namespaces, parameters pink, self/cls as builtins.
    const OVERRIDE: &str = r#"
        [
          "if" "elif" "else" "for" "while" "break" "continue" "return"
          "try" "except" "finally" "raise" "with" "import" "from"
          "yield" "await" "match" "case" "assert"
        ] @keyword.control
        [(true) (false)] @constant.builtin.boolean
        (none) @constant.builtin.null
        (class_definition name: (identifier) @type)
        ((type (identifier) @type.builtin)
         (#match? @type.builtin "^(int|float|complex|str|bytes|bytearray|bool|list|tuple|dict|set|frozenset|object|type)$"))
        (import_statement name: (dotted_name (identifier) @namespace))
        (import_from_statement module_name: (dotted_name (identifier) @namespace))
        (parameters (identifier) @variable.parameter)
        (lambda_parameters (identifier) @variable.parameter)
        (default_parameter name: (identifier) @variable.parameter)
        (typed_parameter (identifier) @variable.parameter)
        (typed_default_parameter name: (identifier) @variable.parameter)
        (parameters (list_splat_pattern (identifier) @variable.parameter))
        (parameters (dictionary_splat_pattern (identifier) @variable.parameter))
    "#;
    // Separate source (highest priority): in one source the parameter
    // patterns claim `self` first, but Athas colours a method's
    // self/cls as a builtin.
    const SELF_OVERRIDE: &str = r#"
        ((identifier) @variable.builtin
         (#match? @variable.builtin "^(self|cls)$"))
    "#;
    let language = tree_sitter::Language::new(tree_sitter_python::LANGUAGE);
    parse_with_query(
        &language,
        "Python",
        &[
            tree_sitter_python::HIGHLIGHTS_QUERY,
            OVERRIDE,
            SELF_OVERRIDE,
        ],
        text,
        old_tree,
        "python",
    )
}

#[cfg(feature = "lang-xml")]
fn parse_xml(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // tree-sitter-xml exports no query constant; this compact query
    // follows its node names (STag/ETag/Attribute/…).
    const QUERY: &str = r#"
        "xml" @keyword
        [ "version" "encoding" "standalone" ] @property
        (STag (Name) @tag)
        (ETag (Name) @tag)
        (EmptyElemTag (Name) @tag)
        (Attribute (Name) @attribute)
        (Attribute (AttValue) @string)
        (Comment) @comment
        (EntityRef) @constant
        (CharRef) @constant
        (doctypedecl "DOCTYPE" @keyword)
        (doctypedecl (Name) @type)
        (PI (PITarget) @keyword)
    "#;
    let language = tree_sitter::Language::new(tree_sitter_xml::LANGUAGE_XML);
    parse_with_query(&language, "XML", &[QUERY], text, old_tree, "xml")
}

#[cfg(feature = "lang-php")]
fn parse_php(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    let language = tree_sitter::Language::new(tree_sitter_php::LANGUAGE_PHP);
    parse_with_query(
        &language,
        "PHP",
        &[tree_sitter_php::HIGHLIGHTS_QUERY],
        text,
        old_tree,
        "php",
    )
}

#[cfg(feature = "lang-json")]
fn parse_json(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // Athas-style override: booleans/null as constants (the bundled
    // query captures them as @type.builtin, which paints yellow).
    const OVERRIDE: &str = r#"
        [(true) (false)] @constant.builtin.boolean
        (null) @constant.builtin.null
    "#;
    let language = tree_sitter::Language::new(tree_sitter_json::LANGUAGE);
    parse_with_query(
        &language,
        "JSON",
        &[tree_sitter_json::HIGHLIGHTS_QUERY, OVERRIDE],
        text,
        old_tree,
        "json",
    )
}

#[cfg(feature = "lang-markdown")]
fn parse_markdown(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    // Two grammars: the block grammar sees headings, fences and
    // paragraphs; the text inside a paragraph is held in `inline`
    // nodes and belongs to a second grammar. Following the grammar's
    // own injection query, each `inline` node is reparsed with the
    // inline grammar and its spans offset back into the document.
    // Block spans stay first after the sort, so block-level colour
    // (e.g. a whole heading) wins where the two overlap.
    let language = tree_sitter::Language::new(tree_sitter_md::LANGUAGE);
    let (tree, mut spans) = parse_with_query(
        &language,
        "Markdown",
        &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        text,
        old_tree,
        "md-block",
    );
    if let Some(tree) = &tree {
        let inline_language = tree_sitter::Language::new(tree_sitter_md::INLINE_LANGUAGE);
        let mut inline_nodes = Vec::new();
        collect_inline_nodes(tree.root_node(), &mut inline_nodes);
        for (start, end) in inline_nodes {
            let Some(slice) = text.get(start..end) else {
                continue;
            };
            let (_, mut inline_spans) = parse_with_query(
                &inline_language,
                "MarkdownInline",
                &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
                slice,
                None,
                "md-inline",
            );
            for span in &mut inline_spans {
                span.start += start;
                span.end += start;
            }
            spans.extend(inline_spans);
        }
        spans.sort_by_key(|span| span.start);
    }
    (tree, spans)
}

/// Byte ranges of every `inline` node in the block tree (the injection
/// points), without descending into them.
#[cfg(feature = "lang-markdown")]
fn collect_inline_nodes(node: tree_sitter::Node<'_>, out: &mut Vec<(usize, usize)>) {
    if node.kind() == "inline" {
        out.push((node.start_byte(), node.end_byte()));
        return;
    }
    for i in 0..node.child_count() {
        if let Some(child) = node.child(i) {
            collect_inline_nodes(child, out);
        }
    }
}

#[cfg(all(test, feature = "lang-html"))]
mod tests {
    use super::*;

    #[test]
    fn html_spans_cover_tags_attributes_strings_comments() {
        let text = r#"<div class="x">hi<!-- c --></div>"#;
        let (_, spans) = parse_html(text, None);
        // Sorted by start byte.
        assert!(spans.windows(2).all(|pair| pair[0].start <= pair[1].start));
        let has =
            |start: usize, end: usize, key: SyntaxKey| spans.contains(&Span { start, end, key });
        assert!(has(1, 4, SyntaxKey::Tag), "opening tag name: {spans:?}");
        assert!(has(5, 10, SyntaxKey::Attribute), "attribute name");
        // Bundled query captures the value without its quotes.
        assert!(has(12, 13, SyntaxKey::String), "attribute value");
        assert!(has(17, 27, SyntaxKey::Comment), "comment");
        assert!(has(29, 32, SyntaxKey::Tag), "closing tag name");
    }

    #[test]
    fn html_incomplete_tag_keeps_next_lines_coloured() {
        // Repro: typing `<div class=` on its own line made tree-sitter-html
        // swallow the next line into the open attribute as an ERROR, so its
        // `div` and `class` painted plain. The error fallback recovers them.
        let text = "      <div class=\n      <div class=\"header-center\">\n        <div class=\"status-pill\">\n";
        let (_, spans) = parse(Language::Html, text, None);
        let line1_start = text.find("      <div class=\"").expect("line 1");
        let line1 = "      <div class=\"header-center\">";
        let runs = line_runs(&spans, line1, line1_start);
        assert_eq!(
            runs,
            vec![
                (6, None),
                (1, Some(SyntaxKey::Punctuation)),
                (3, Some(SyntaxKey::Tag)),
                (1, None),
                (5, Some(SyntaxKey::Attribute)),
                (2, None),
                (13, Some(SyntaxKey::String)),
                (1, None),
                (1, Some(SyntaxKey::Punctuation)),
            ],
            "{runs:?}"
        );
        // The following intact tag keeps its normal colours too.
        let line2 = "        <div class=\"status-pill\">";
        let line2_start = text.find(line2).expect("line 2");
        let runs2 = line_runs(&spans, line2, line2_start);
        assert!(runs2.contains(&(3, Some(SyntaxKey::Tag))));
        assert!(runs2.contains(&(5, Some(SyntaxKey::Attribute))));
    }

    #[test]
    fn line_runs_cover_the_line() {
        let spans = [Span {
            start: 1,
            end: 4,
            key: SyntaxKey::Tag,
        }];
        assert_eq!(
            line_runs(&spans, "<div>", 0),
            vec![(1, None), (3, Some(SyntaxKey::Tag)), (1, None)]
        );
        // No spans: plain line.
        assert!(line_runs(&[], "<div>", 0).is_empty());
        // Offset line: span from before the line is clipped to it.
        let spans = [Span {
            start: 99,
            end: 101,
            key: SyntaxKey::Tag,
        }];
        assert_eq!(
            line_runs(&spans, "xy", 100),
            vec![(1, Some(SyntaxKey::Tag)), (1, None)]
        );
    }

    #[test]
    fn line_runs_find_spans_among_many_and_straddlers() {
        // 100k spans (3 per line over ~33k lines): the middle line must
        // still resolve exactly its own spans via the binary search.
        let mut spans = Vec::new();
        for i in 0..100_000usize {
            spans.push(Span {
                start: i * 10,
                end: i * 10 + 4,
                key: SyntaxKey::String,
            });
        }
        let runs = line_runs(&spans, "0123456789", 500_000);
        assert_eq!(runs, vec![(4, Some(SyntaxKey::String)), (6, None)]);

        // A span starting on a previous line and straddling into this one
        // covers the whole line. (Spans are disjoint after resolve_overlaps.)
        let spans = [Span {
            start: 90,
            end: 200,
            key: SyntaxKey::String,
        }];
        assert_eq!(
            line_runs(&spans, "wxyz", 96),
            vec![(4, Some(SyntaxKey::String))]
        );
        // A multi-line span with inner spans that already ended on earlier
        // lines still reaches this line (the old bounded lookback stopped at
        // the first non-straddling span and painted the line plain).
        let mut spans = vec![Span {
            start: 10,
            end: 200,
            key: SyntaxKey::String,
        }];
        for inner in 0..40usize {
            spans.push(Span {
                start: 20 + inner * 3,
                end: 22 + inner * 3,
                key: SyntaxKey::Function,
            });
        }
        resolve_overlaps(&mut spans);
        assert_eq!(
            line_runs(&spans, "wxyz", 150),
            vec![(4, Some(SyntaxKey::String))]
        );
    }

    #[test]
    fn line_runs_clamp_stale_boundaries_to_char_boundaries() {
        // Span parsed from older text: its end (byte 3) is inside '🎲'
        // (bytes 2..6) of the current text. It must floor to byte 2, never
        // slice mid-character.
        let spans = [Span {
            start: 0,
            end: 3,
            key: SyntaxKey::Tag,
        }];
        let runs = line_runs(&spans, "ab🎲cd", 0);
        assert_eq!(runs, vec![(2, Some(SyntaxKey::Tag)), (6, None)]);
        assert_eq!(
            runs.iter().map(|(len, _)| len).sum::<usize>(),
            "ab🎲cd".len()
        );
    }

    #[test]
    fn line_runs_overlap_keeps_first_span() {
        // Quoted attribute value (11..14) contains the inner value (12..13);
        // the outer span wins and lengths still cover the line exactly.
        let text = r#"<div class="x">hi</div>"#;
        let spans = [
            Span {
                start: 11,
                end: 14,
                key: SyntaxKey::String,
            },
            Span {
                start: 12,
                end: 13,
                key: SyntaxKey::String,
            },
        ];
        let runs = line_runs(&spans, text, 0);
        assert_eq!(runs.iter().map(|(len, _)| len).sum::<usize>(), text.len());
        assert!(runs.contains(&(3, Some(SyntaxKey::String))));
    }

    fn adjusted(spans: &[Span], edit_start: usize, removed: usize, inserted: usize) -> Vec<Span> {
        let mut spans = spans.to_vec();
        adjust_spans_in_place(&mut spans, edit_start, removed, inserted);
        spans
    }

    #[test]
    fn adjust_spans_shifts_following_spans() {
        let spans = [
            Span {
                start: 1,
                end: 4,
                key: SyntaxKey::Tag,
            },
            Span {
                start: 10,
                end: 14,
                key: SyntaxKey::Tag,
            },
        ];
        // Insert 2 bytes at 6: first span unchanged, second shifts by +2.
        assert_eq!(
            adjusted(&spans, 6, 0, 2),
            vec![
                Span {
                    start: 1,
                    end: 4,
                    key: SyntaxKey::Tag
                },
                Span {
                    start: 12,
                    end: 16,
                    key: SyntaxKey::Tag
                },
            ]
        );
        // Delete 3 bytes at 6: second span shifts by -3.
        let shifted = adjusted(&spans, 6, 3, 0);
        assert_eq!(shifted[1].start, 7);
        assert_eq!(shifted[1].end, 11);
    }

    #[test]
    fn adjust_spans_keeps_tokens_an_edit_touches() {
        let spans = [
            Span {
                start: 1,
                end: 4,
                key: SyntaxKey::Tag,
            },
            Span {
                start: 10,
                end: 14,
                key: SyntaxKey::String,
            },
        ];
        // Typing inside the string grows the string span instead of dropping
        // it: the other characters of the token keep their colour.
        assert_eq!(
            adjusted(&spans, 12, 0, 1),
            vec![
                Span {
                    start: 1,
                    end: 4,
                    key: SyntaxKey::Tag
                },
                Span {
                    start: 10,
                    end: 15,
                    key: SyntaxKey::String
                },
            ]
        );
        // Deleting inside the string shrinks it by the removed length.
        assert_eq!(
            adjusted(&spans, 12, 1, 0),
            vec![
                Span {
                    start: 1,
                    end: 4,
                    key: SyntaxKey::Tag
                },
                Span {
                    start: 10,
                    end: 13,
                    key: SyntaxKey::String
                },
            ]
        );
        // Replacing across the string keeps only the surviving tail.
        assert_eq!(
            adjusted(&spans, 12, 1, 3),
            vec![
                Span {
                    start: 1,
                    end: 4,
                    key: SyntaxKey::Tag
                },
                Span {
                    start: 10,
                    end: 16,
                    key: SyntaxKey::String
                },
            ]
        );
        // A span wholly inside the removed range collapses and is dropped.
        let inner = [Span {
            start: 2,
            end: 3,
            key: SyntaxKey::Tag,
        }];
        assert!(adjusted(&inner, 2, 1, 0).is_empty());
    }

    #[test]
    fn adjust_spans_insertion_at_token_edges() {
        let spans = [Span {
            start: 5,
            end: 9,
            key: SyntaxKey::String,
        }];
        // Insert exactly at the token start: the token keeps covering the
        // typed characters through editing until the reparse lands.
        assert_eq!(
            adjusted(&spans, 5, 0, 2),
            vec![Span {
                start: 5,
                end: 11,
                key: SyntaxKey::String
            }]
        );
        // Insert exactly at the token end: token unchanged.
        assert_eq!(adjusted(&spans, 9, 0, 2), spans);
    }

    #[test]
    fn resolve_overlaps_takes_first_start_and_keeps_tails() {
        // Outer string claims 10..40; nested spans inside vanish; a span that
        // starts inside but extends past the outer one keeps its tail.
        let mut spans = vec![
            Span {
                start: 10,
                end: 40,
                key: SyntaxKey::String,
            },
            Span {
                start: 15,
                end: 20,
                key: SyntaxKey::Function,
            },
            Span {
                start: 30,
                end: 50,
                key: SyntaxKey::Type,
            },
        ];
        resolve_overlaps(&mut spans);
        assert_eq!(
            spans,
            vec![
                Span {
                    start: 10,
                    end: 40,
                    key: SyntaxKey::String
                },
                Span {
                    start: 40,
                    end: 50,
                    key: SyntaxKey::Type
                },
            ]
        );
    }

    #[test]
    fn input_edit_describes_insert_delete_and_replace() {
        let edit = input_edit(0, tree_sitter::Point { row: 0, column: 0 }, "", "    ");
        assert_eq!(edit.start_byte, 0);
        assert_eq!(edit.old_end_byte, 0);
        assert_eq!(edit.new_end_byte, 4);
        assert_eq!(edit.new_end_position.column, 4);

        // Deleting "a\nbc" from (2, 3): old end is (3, 2), new end is the start.
        let edit = input_edit(10, tree_sitter::Point { row: 2, column: 3 }, "a\nbc", "");
        assert_eq!(edit.old_end_byte, 14);
        assert_eq!(edit.new_end_byte, 10);
        assert_eq!(edit.old_end_position.row, 3);
        assert_eq!(edit.old_end_position.column, 2);
        assert_eq!(edit.new_end_position.row, 2);
        assert_eq!(edit.new_end_position.column, 3);

        // Inserting a newline moves the new end to the next row, column 0.
        let edit = input_edit(5, tree_sitter::Point { row: 1, column: 2 }, "", "\n");
        assert_eq!(edit.new_end_position.row, 2);
        assert_eq!(edit.new_end_position.column, 0);
    }

    #[test]
    fn edited_tree_reparse_shifts_spans() {
        // Regression test: Tab before <!DOCTYPE html> shifted colors because
        // the previous tree was reused without Tree::edit. With the edit
        // applied, spans land on the shifted text.
        let text = "<!DOCTYPE html>\n<html lang=\"en\"></html>";
        let (tree, _) = parse_html(text, None);
        let mut tree = tree.expect("initial tree");
        tree.edit(&input_edit(
            0,
            tree_sitter::Point { row: 0, column: 0 },
            "",
            "    ",
        ));
        let edited = format!("    {text}");
        let (_, spans) = parse_html(&edited, Some(tree));
        assert!(
            spans.contains(&Span {
                start: 21,
                end: 25,
                key: SyntaxKey::Tag
            }),
            "html tag span shifted by the insert: {spans:?}"
        );
        assert!(
            spans
                .iter()
                .any(|span| span.key == SyntaxKey::Attribute && span.start == 26),
            "attribute span shifted by the insert: {spans:?}"
        );
    }

    #[test]
    fn html_reparse_reuses_previous_tree() {
        let (tree, _) = parse_html("<div></div>", None);
        assert!(tree.is_some());
        let (tree2, spans) = parse_html("<span>x</span>", tree);
        assert!(tree2.is_some());
        assert!(spans.iter().any(|span| span.key == SyntaxKey::Tag));
    }
}

#[cfg(all(test, feature = "lang-css"))]
mod css_tests {
    use super::*;

    fn span_of<'a>(text: &str, spans: &'a [Span], needle: &str, key: SyntaxKey) -> &'a Span {
        let start = text.find(needle).expect("needle in sample");
        spans
            .iter()
            .find(|span| span.start == start && span.end == start + needle.len() && span.key == key)
            .unwrap_or_else(|| panic!("no {key:?} span for {needle:?}: {spans:?}"))
    }

    #[test]
    fn css_spans_cover_selectors_declarations_values_comments() {
        let text = "div.card { color: #fff; width: 10px; content: \"hi\"; } /* c */";
        let (_, spans) = parse_css(text, None);
        assert!(spans.windows(2).all(|pair| pair[0].start <= pair[1].start));
        span_of(text, &spans, "div", SyntaxKey::Tag);
        // CSS override: class selectors are yellow, unlike @property sky-blue.
        span_of(text, &spans, "card", SyntaxKey::Type);
        span_of(text, &spans, "color", SyntaxKey::Property);
        // ...and hex colours as @string.
        span_of(text, &spans, "#fff", SyntaxKey::String);
        span_of(text, &spans, "width", SyntaxKey::Property);
        span_of(text, &spans, "10px", SyntaxKey::Number);
        span_of(text, &spans, "\"hi\"", SyntaxKey::String);
        span_of(text, &spans, "/* c */", SyntaxKey::Comment);
    }

    #[test]
    fn css_spans_cover_functions_pseudo_and_important() {
        let text = "a:hover { width: calc(100% - 10px); margin: 1.5em !important; }";
        let (_, spans) = parse_css(text, None);
        span_of(text, &spans, "a", SyntaxKey::Tag);
        // Bundled CSS query captures pseudo-classes as @attribute.
        span_of(text, &spans, "hover", SyntaxKey::Attribute);
        // CSS override: function names paint as builtins (pink), like Athas.
        span_of(text, &spans, "calc", SyntaxKey::Tag);
        span_of(text, &spans, "1.5em", SyntaxKey::Number);
        span_of(text, &spans, "!important", SyntaxKey::Keyword);
    }

    #[test]
    fn css_overrides_match_athas_for_functions_and_universal() {
        let text = "* { color: rgba(15, 23, 42, 0.75); }";
        let (_, spans) = parse_css(text, None);
        // Universal selector: peach constant, not bundled @tag pink.
        span_of(text, &spans, "*", SyntaxKey::Constant);
        // Function name: pink builtin, not bundled @function blue.
        span_of(text, &spans, "rgba", SyntaxKey::Tag);
    }

    #[test]
    fn css_reparse_reuses_previous_tree() {
        let (tree, _) = parse_css("div { color: red; }", None);
        assert!(tree.is_some());
        let (tree2, spans) = parse_css("span { color: blue; }", tree);
        assert!(tree2.is_some());
        assert!(spans.iter().any(|span| span.key == SyntaxKey::Tag));
    }
}

#[cfg(all(test, feature = "lang-javascript"))]
mod js_tests {
    use super::*;

    fn span_of<'a>(text: &str, spans: &'a [Span], needle: &str, key: SyntaxKey) -> &'a Span {
        let start = text.find(needle).expect("needle in sample");
        spans
            .iter()
            .find(|span| span.start == start && span.end == start + needle.len() && span.key == key)
            .unwrap_or_else(|| panic!("no {key:?} span for {needle:?}: {spans:?}"))
    }

    #[test]
    fn js_spans_cover_keywords_numbers_strings_comments() {
        let text = "const x = 42; // hi\nfunction greet(name) { return \"hi \" + name; }";
        let (_, spans) = parse_javascript(text, None);
        assert!(spans.windows(2).all(|pair| pair[0].start <= pair[1].start));
        span_of(text, &spans, "const", SyntaxKey::Keyword);
        span_of(text, &spans, "42", SyntaxKey::Number);
        span_of(text, &spans, "// hi", SyntaxKey::Comment);
        span_of(text, &spans, "function", SyntaxKey::Keyword);
        span_of(text, &spans, "greet", SyntaxKey::Function);
        span_of(text, &spans, "\"hi \"", SyntaxKey::String);
        span_of(text, &spans, "return", SyntaxKey::Keyword);
    }

    #[test]
    fn js_spans_cover_class_template_regex_and_constants() {
        let text = "class Foo extends Bar {}\nconst t = `a ${x}`; const b = true; const r = /ab+/;";
        let (_, spans) = parse_javascript(text, None);
        span_of(text, &spans, "class", SyntaxKey::Keyword);
        // Bundled JS query captures class names as @constructor → Type (yellow).
        span_of(text, &spans, "Foo", SyntaxKey::Type);
        span_of(text, &spans, "extends", SyntaxKey::Keyword);
        span_of(text, &spans, "`a ${x}`", SyntaxKey::String);
        span_of(text, &spans, "true", SyntaxKey::Constant);
        // ...and regex literals as @string (no @regexp capture at this version).
        span_of(text, &spans, "/ab+/", SyntaxKey::String);
    }

    #[test]
    fn js_builtins_and_parameters_match_athas() {
        let text = "function f(alpha) { return document.title + this.x; }";
        let (_, spans) = parse_javascript(text, None);
        // @variable.builtin (via #match? globals and `this`) paints pink.
        span_of(text, &spans, "document", SyntaxKey::Tag);
        span_of(text, &spans, "this", SyntaxKey::Tag);
        // Parameters take Athas's parameter colour via the Invalid slot.
        span_of(text, &spans, "alpha", SyntaxKey::Invalid);
    }

    #[test]
    fn jsx_tags_are_coloured() {
        // ".jsx" files route here: the JS grammar parses JSX elements and
        // the bundled query captures the tag names.
        let text = "const el = <div className=\"x\">hi</div>;";
        let (_, spans) = parse_javascript(text, None);
        let tag = spans
            .iter()
            .find(|span| &text[span.start..span.end] == "div")
            .unwrap_or_else(|| panic!("no span for jsx tag: {spans:?}"));
        assert_ne!(tag.key, SyntaxKey::Invalid);
    }

    #[test]
    fn js_multiline_template_colours_every_line() {
        // Regression: typed lines inside a multi-line template literal lost
        // their string colour because the bounded lookback for straddling
        // spans stopped at the template's inner (already ended) spans.
        let text = "const t = `first\nsecond ${a} and ${b}\nlast line`;\n";
        let (_, spans) = parse(Language::JavaScript, text, None);
        assert!(
            spans.windows(2).all(|p| p[0].end <= p[1].start),
            "{spans:?}"
        );
        let mut line_start = 0usize;
        for line in text.split('\n') {
            if line.starts_with("last line") {
                let runs = line_runs(&spans, line, line_start);
                assert_eq!(
                    runs,
                    vec![
                        (10, Some(SyntaxKey::String)),
                        (1, Some(SyntaxKey::Punctuation))
                    ],
                    "{runs:?}"
                );
            }
            line_start += line.len() + 1;
        }
    }

    #[test]
    fn js_incomplete_line_keeps_following_line_coloured() {
        // Typing an unfinished `const x =` line made tree-sitter's error
        // recovery fold the next declaration into its assignment, so the
        // following line's `const` keyword lost its colour.
        let text = "const a = 1;\nconst x = \nconst b = 2;\n";
        let (_, spans) = parse(Language::JavaScript, text, None);
        let line_start = text.find("const b = 2;").expect("line 2");
        let runs = line_runs(&spans, "const b = 2;", line_start);
        assert_eq!(
            runs.first(),
            Some(&(5, Some(SyntaxKey::Keyword))),
            "{runs:?}"
        );
        assert!(runs.contains(&(1, Some(SyntaxKey::Operator))), "{runs:?}");
        assert!(runs.contains(&(1, Some(SyntaxKey::Number))), "{runs:?}");
    }

    #[test]
    fn js_reparse_reuses_previous_tree() {
        let (tree, _) = parse_javascript("const a = 1;", None);
        assert!(tree.is_some());
        let (tree2, spans) = parse_javascript("const b = 2;", tree);
        assert!(tree2.is_some());
        assert!(spans.iter().any(|span| span.key == SyntaxKey::Number));
    }
}

#[cfg(test)]
#[cfg(any(
    feature = "lang-python",
    feature = "lang-typescript",
    feature = "lang-xml",
    feature = "lang-php",
    feature = "lang-json",
    feature = "lang-markdown"
))]
mod added_language_tests {
    use super::*;

    #[cfg(any(
        feature = "lang-python",
        feature = "lang-typescript",
        feature = "lang-xml",
        feature = "lang-php",
        feature = "lang-json"
    ))]
    fn span_of<'a>(text: &str, spans: &'a [Span], needle: &str, key: SyntaxKey) -> &'a Span {
        let start = text.find(needle).expect("needle in sample");
        spans
            .iter()
            .find(|span| span.start == start && span.end == start + needle.len() && span.key == key)
            .unwrap_or_else(|| panic!("no {key:?} span for {needle:?}: {spans:?}"))
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_multiline_string_colours_its_inner_lines() {
        let text = "x = 1\ns = f\"\"\"first\n{some_call(a)} more\nthird\n\"\"\"\n";
        let (_, spans) = parse(Language::Python, text, None);
        assert!(
            spans.windows(2).all(|p| p[0].end <= p[1].start),
            "{spans:?}"
        );
        let mut line_start = 0usize;
        for line in text.split('\n') {
            if line == "third" {
                let runs = line_runs(&spans, line, line_start);
                assert_eq!(runs, vec![(5, Some(SyntaxKey::String))], "{runs:?}");
            }
            line_start += line.len() + 1;
        }
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_spans_cover_keywords_types_parameters() {
        let text = "class Foo:\n    def m(self, x):\n        if x:\n            return True";
        let (_, spans) = parse_python(text, None);
        span_of(text, &spans, "class", SyntaxKey::Keyword);
        span_of(text, &spans, "Foo", SyntaxKey::Type);
        span_of(text, &spans, "self", SyntaxKey::Tag);
        span_of(text, &spans, "if", SyntaxKey::Keyword);
        span_of(text, &spans, "return", SyntaxKey::Keyword);
        span_of(text, &spans, "True", SyntaxKey::Constant);
        assert!(
            spans
                .iter()
                .any(|span| span.key == SyntaxKey::Invalid && &text[span.start..span.end] == "x")
        );
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn typescript_spans_cover_types_and_values() {
        let text = "const n: number = 42;";
        let (_, spans) = parse_typescript(text, None);
        span_of(text, &spans, "const", SyntaxKey::Keyword);
        span_of(text, &spans, "number", SyntaxKey::Type);
        span_of(text, &spans, "42", SyntaxKey::Number);
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn tsx_spans_cover_tags() {
        let text = r#"const el = <div className="x">hi</div>;"#;
        let (_, spans) = parse_tsx(text, None);
        span_of(text, &spans, "div", SyntaxKey::Tag);
    }

    #[cfg(feature = "lang-xml")]
    #[test]
    fn xml_spans_cover_tags_attributes_values_comments() {
        let text = r#"<root a="v">text</root><!-- c -->"#;
        let (_, spans) = parse_xml(text, None);
        span_of(text, &spans, "root", SyntaxKey::Tag);
        span_of(text, &spans, "a", SyntaxKey::Attribute);
        span_of(text, &spans, "\"v\"", SyntaxKey::String);
        span_of(text, &spans, "<!-- c -->", SyntaxKey::Comment);
    }

    #[cfg(feature = "lang-php")]
    #[test]
    fn php_spans_cover_strings_and_comments() {
        let text = "<?php echo \"hi\"; // c";
        let (_, spans) = parse_php(text, None);
        span_of(text, &spans, "\"hi\"", SyntaxKey::String);
        span_of(text, &spans, "// c", SyntaxKey::Comment);
    }

    #[cfg(feature = "lang-json")]
    #[test]
    fn json_spans_cover_keys_constants_numbers() {
        let text = r#"{"a": true, "b": null, "c": 1.5}"#;
        let (_, spans) = parse_json(text, None);
        // Bundled query paints keys as strings (Athas keeps this too).
        span_of(text, &spans, "\"a\"", SyntaxKey::String);
        span_of(text, &spans, "true", SyntaxKey::Constant);
        span_of(text, &spans, "null", SyntaxKey::Constant);
        span_of(text, &spans, "1.5", SyntaxKey::Number);
    }

    #[cfg(feature = "lang-markdown")]
    #[test]
    fn markdown_block_spans_cover_headings_and_fences() {
        let text = "# Title\n\n```\ncode\n```";
        let (_, spans) = parse_markdown(text, None);
        assert!(
            spans
                .iter()
                .any(|span| span.key == SyntaxKey::Heading && span.start < 8),
            "heading span on the first line: {spans:?}"
        );
        assert!(
            spans
                .iter()
                .any(|span| span.key == SyntaxKey::String
                    && text[span.start..span.end].contains("code")),
            "fenced code span: {spans:?}"
        );
    }

    #[cfg(feature = "lang-markdown")]
    #[test]
    fn markdown_inline_spans_cover_emphasis_code_and_strong() {
        let text = "A *little* `code` and **bold** text.";
        let (_, spans) = parse_markdown(text, None);
        span_of(text, &spans, "*little*", SyntaxKey::Emphasis);
        span_of(text, &spans, "`code`", SyntaxKey::String);
        span_of(text, &spans, "**bold**", SyntaxKey::Strong);
    }
}
