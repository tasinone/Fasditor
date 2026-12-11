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
/// Span boundaries are clamped down to char boundaries of `text`: spans parsed
/// from a previous revision can land mid-character after an edit, and shaping
/// must never slice there (GPUI panics on it).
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

    let mut runs = Vec::new();
    let mut cursor = 0usize;
    for span in spans
        .iter()
        .filter(|span| span.end > line_start_byte && span.start < line_end_byte)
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

/// Shift highlight spans through one edit, so colours follow the text instead
/// of vanishing until the next parse.
///
/// The edit replaced bytes `[edit_start, edit_start + removed_len)` of the old
/// text with `inserted_len` new bytes. Spans entirely before the edit are
/// unchanged, spans entirely after it shift by the length delta, and spans
/// overlapping it are dropped (the reparse will re-derive them). Boundaries
/// stay on char boundaries because the shift is a whole removed/inserted text.
pub fn adjust_spans(
    spans: &[Span],
    edit_start: usize,
    removed_len: usize,
    inserted_len: usize,
) -> Vec<Span> {
    let old_end = edit_start + removed_len;
    let delta = inserted_len as isize - removed_len as isize;
    spans
        .iter()
        .filter_map(|span| {
            if span.end <= edit_start {
                Some(*span)
            } else if span.start >= old_end {
                Some(Span {
                    start: (span.start as isize + delta).max(0) as usize,
                    end: (span.end as isize + delta).max(0) as usize,
                    key: span.key,
                })
            } else {
                None
            }
        })
        .collect()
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
        _ => false,
    }
}

/// Parse `text` and return the new tree plus its highlight spans.
///
/// Passing the previous tree makes the parse incremental: only the edited
/// regions are re-analyzed. Runs on whatever thread calls it — the editor
/// calls it from a background task.
pub fn parse(language: Language, text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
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
    let _ = (language, text);
    (old_tree, Vec::new())
}

/// Parse with one grammar and query, mapping capture names to syntax keys.
#[cfg(any(
    feature = "lang-html",
    feature = "lang-css",
    feature = "lang-javascript"
))]
fn parse_with_query(
    language: &tree_sitter::Language,
    grammar_name: &str,
    query_source: &str,
    capture_map: &[(&str, SyntaxKey)],
    text: &str,
    old_tree: Option<Tree>,
) -> (Option<Tree>, Vec<Span>) {
    use tree_sitter::{Parser, Query, QueryCursor};

    let mut parser = Parser::new();
    if parser.set_language(language).is_err() {
        eprintln!("Fasditor: {grammar_name} grammar could not be loaded");
        return (old_tree, Vec::new());
    }
    let Some(tree) = parser.parse(text, old_tree.as_ref()) else {
        return (old_tree, Vec::new());
    };
    let query = match Query::new(language, query_source) {
        Ok(query) => query,
        Err(error) => {
            eprintln!("Fasditor: {grammar_name} highlight query is invalid: {error}");
            return (Some(tree), Vec::new());
        }
    };
    let capture_keys: Vec<Option<SyntaxKey>> = query
        .capture_names()
        .iter()
        .map(|name| {
            capture_map
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, key)| *key)
        })
        .collect();

    let mut spans = Vec::new();
    let mut cursor = QueryCursor::new();
    let root = tree.root_node();
    for query_match in cursor.matches(&query, root, text.as_bytes()) {
        for capture in query_match.captures {
            if let Some(key) = capture_keys[capture.index as usize] {
                spans.push(Span {
                    start: capture.node.start_byte(),
                    end: capture.node.end_byte(),
                    key,
                });
            }
        }
    }
    spans.sort_by_key(|span| span.start);
    (Some(tree), spans)
}

#[cfg(feature = "lang-html")]
fn parse_html(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    const QUERY_SOURCE: &str = r#"
        (tag_name) @tag
        (attribute_name) @property
        (quoted_attribute_value) @string
        (attribute_value) @string
        (comment) @comment
    "#;
    let language = tree_sitter::Language::new(tree_sitter_html::LANGUAGE);
    parse_with_query(
        &language,
        "HTML",
        QUERY_SOURCE,
        &[
            ("tag", SyntaxKey::Tag),
            ("property", SyntaxKey::Property),
            ("string", SyntaxKey::String),
            ("comment", SyntaxKey::Comment),
        ],
        text,
        old_tree,
    )
}

#[cfg(feature = "lang-css")]
fn parse_css(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    const QUERY_SOURCE: &str = r#"
        (comment) @comment
        (tag_name) @tag
        (class_selector (class_name (identifier) @class))
        (id_selector (id_name) @id)
        (pseudo_class_selector (class_name (identifier) @pseudo))
        (attribute_name) @property
        (property_name) @property
        (feature_name) @property
        (string_value) @string
        (integer_value) @number
        (float_value) @number
        (color_value) @constant
        (function_name) @function
        (important) @keyword
    "#;
    let language = tree_sitter::Language::new(tree_sitter_css::LANGUAGE);
    parse_with_query(
        &language,
        "CSS",
        QUERY_SOURCE,
        &[
            ("comment", SyntaxKey::Comment),
            ("tag", SyntaxKey::Tag),
            ("class", SyntaxKey::Type),
            ("id", SyntaxKey::Type),
            ("pseudo", SyntaxKey::Meta),
            ("property", SyntaxKey::Property),
            ("string", SyntaxKey::String),
            ("number", SyntaxKey::Number),
            ("constant", SyntaxKey::Constant),
            ("function", SyntaxKey::Function),
            ("keyword", SyntaxKey::Keyword),
        ],
        text,
        old_tree,
    )
}

#[cfg(feature = "lang-javascript")]
fn parse_javascript(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    const QUERY_SOURCE: &str = r#"
        (comment) @comment
        (number) @number
        (string) @string
        (template_string) @string
        (regex) @regexp
        (true) @constant
        (false) @constant
        (null) @constant
        (undefined) @constant
        (function_declaration name: (identifier) @function)
        (generator_function_declaration name: (identifier) @function)
        (class_declaration name: (identifier) @type)
        (property_identifier) @property
        [
          "const" "let" "var" "function" "return" "if" "else" "for" "while"
          "do" "switch" "case" "default" "break" "continue" "new" "delete"
          "typeof" "instanceof" "in" "of" "class" "extends" "import" "export"
          "from" "async" "await" "yield" "static"
        ] @keyword
        [
          "=>" "===" "!==" "==" "!=" "&&" "||" "!" ">" "<" ">=" "<=" "+" "-"
          "*" "/" "%" "=" "+=" "-=" "*=" "/=" "++" "--"
        ] @operator
    "#;
    let language = tree_sitter::Language::new(tree_sitter_javascript::LANGUAGE);
    parse_with_query(
        &language,
        "JavaScript",
        QUERY_SOURCE,
        &[
            ("comment", SyntaxKey::Comment),
            ("number", SyntaxKey::Number),
            ("string", SyntaxKey::String),
            ("regexp", SyntaxKey::Regexp),
            ("constant", SyntaxKey::Constant),
            ("function", SyntaxKey::Function),
            ("type", SyntaxKey::Type),
            ("property", SyntaxKey::Property),
            ("keyword", SyntaxKey::Keyword),
            ("operator", SyntaxKey::Operator),
        ],
        text,
        old_tree,
    )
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
        assert!(has(5, 10, SyntaxKey::Property), "attribute name");
        assert!(has(11, 14, SyntaxKey::String), "quoted attribute value");
        assert!(has(17, 27, SyntaxKey::Comment), "comment");
        assert!(has(29, 32, SyntaxKey::Tag), "closing tag name");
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
            adjust_spans(&spans, 6, 0, 2),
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
        let adjusted = adjust_spans(&spans, 6, 3, 0);
        assert_eq!(adjusted[1].start, 7);
        assert_eq!(adjusted[1].end, 11);
    }

    #[test]
    fn adjust_spans_drops_overlapping_spans() {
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
        // Replacing bytes 2..12 overlaps both spans partially/wholly.
        assert!(adjust_spans(&spans, 2, 10, 1).is_empty());
        // Typing inside a token drops only that token.
        let adjusted = adjust_spans(&spans, 2, 0, 1);
        assert_eq!(
            adjusted,
            vec![Span {
                start: 11,
                end: 15,
                key: SyntaxKey::Tag
            }]
        );
    }

    #[test]
    fn adjust_spans_insertion_at_token_edges() {
        let spans = [Span {
            start: 5,
            end: 9,
            key: SyntaxKey::String,
        }];
        // Insert exactly at the token start: token shifts right intact.
        assert_eq!(
            adjust_spans(&spans, 5, 0, 2),
            vec![Span {
                start: 7,
                end: 11,
                key: SyntaxKey::String
            }]
        );
        // Insert exactly at the token end: token unchanged.
        assert_eq!(adjust_spans(&spans, 9, 0, 2), spans);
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
                .any(|span| span.key == SyntaxKey::Property && span.start == 26),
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
        span_of(text, &spans, "card", SyntaxKey::Type);
        span_of(text, &spans, "color", SyntaxKey::Property);
        span_of(text, &spans, "#fff", SyntaxKey::Constant);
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
        span_of(text, &spans, "hover", SyntaxKey::Meta);
        span_of(text, &spans, "calc", SyntaxKey::Function);
        span_of(text, &spans, "1.5em", SyntaxKey::Number);
        span_of(text, &spans, "!important", SyntaxKey::Keyword);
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
        span_of(text, &spans, "Foo", SyntaxKey::Type);
        span_of(text, &spans, "extends", SyntaxKey::Keyword);
        span_of(text, &spans, "`a ${x}`", SyntaxKey::String);
        span_of(text, &spans, "true", SyntaxKey::Constant);
        span_of(text, &spans, "/ab+/", SyntaxKey::Regexp);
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
