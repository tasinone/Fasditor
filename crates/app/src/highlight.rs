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

/// Whether highlighting is available for `language` in this build.
pub fn is_enabled(language: Language) -> bool {
    match language {
        #[cfg(feature = "lang-html")]
        Language::Html => true,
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
    let _ = (language, text);
    (old_tree, Vec::new())
}

#[cfg(feature = "lang-html")]
fn parse_html(text: &str, old_tree: Option<Tree>) -> (Option<Tree>, Vec<Span>) {
    use tree_sitter::{Parser, Query, QueryCursor};

    const QUERY_SOURCE: &str = r#"
        (tag_name) @tag
        (attribute_name) @property
        (quoted_attribute_value) @string
        (attribute_value) @string
        (comment) @comment
    "#;

    let language = tree_sitter::Language::new(tree_sitter_html::LANGUAGE);
    let mut parser = Parser::new();
    if parser.set_language(&language).is_err() {
        eprintln!("Fasditor: HTML grammar could not be loaded");
        return (old_tree, Vec::new());
    }
    let Some(tree) = parser.parse(text, old_tree.as_ref()) else {
        return (old_tree, Vec::new());
    };
    let query = match Query::new(&language, QUERY_SOURCE) {
        Ok(query) => query,
        Err(error) => {
            eprintln!("Fasditor: HTML highlight query is invalid: {error}");
            return (Some(tree), Vec::new());
        }
    };
    let capture_keys: Vec<Option<SyntaxKey>> = query
        .capture_names()
        .iter()
        .map(|name| match *name {
            "tag" => Some(SyntaxKey::Tag),
            "property" => Some(SyntaxKey::Property),
            "string" => Some(SyntaxKey::String),
            "comment" => Some(SyntaxKey::Comment),
            _ => None,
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
    fn html_reparse_reuses_previous_tree() {
        let (tree, _) = parse_html("<div></div>", None);
        assert!(tree.is_some());
        let (tree2, spans) = parse_html("<span>x</span>", tree);
        assert!(tree2.is_some());
        assert!(spans.iter().any(|span| span.key == SyntaxKey::Tag));
    }
}
