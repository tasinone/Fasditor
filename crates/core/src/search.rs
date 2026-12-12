//! Text search for the prompt bar's Find/Replace modes. Ranges are char
//! indices into the text, matching the rest of core's coordinate system.
//!
//! Regular-expression search is not implemented yet: std has no regex engine,
//! and adding one is a dependency decision for the owner. Until then the
//! regex option reports [`SearchError::RegexUnsupported`] and the prompt bar
//! keeps the previous highlights, per the spec's invalid-regex behaviour.

use std::ops::Range;

/// How a search compares text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchOptions {
    pub match_case: bool,
    pub regex: bool,
    pub whole_word: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchError {
    /// Regex mode was requested but no regex engine is bundled yet.
    RegexUnsupported,
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchError::RegexUnsupported => {
                formatter.write_str("Regular expressions are not available yet.")
            }
        }
    }
}

impl std::error::Error for SearchError {}

fn chars_equal(a: char, b: char, match_case: bool) -> bool {
    if match_case {
        a == b
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Find all non-overlapping matches of `query` in `text`, left to right.
/// An empty query matches nothing.
pub fn find_matches(
    text: &str,
    query: &str,
    options: SearchOptions,
) -> Result<Vec<Range<usize>>, SearchError> {
    if options.regex {
        return Err(SearchError::RegexUnsupported);
    }
    let text_chars: Vec<char> = text.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.is_empty() || query_chars.len() > text_chars.len() {
        return Ok(Vec::new());
    }
    let mut matches = Vec::new();
    let mut start = 0usize;
    while start + query_chars.len() <= text_chars.len() {
        let found = (start..=text_chars.len() - query_chars.len()).find(|&i| {
            text_chars[i..i + query_chars.len()]
                .iter()
                .zip(&query_chars)
                .all(|(&a, &b)| chars_equal(a, b, options.match_case))
        });
        let Some(i) = found else {
            break;
        };
        let end = i + query_chars.len();
        let whole_word_ok = !options.whole_word
            || ((i == 0 || !is_word_char(text_chars[i - 1]))
                && (end >= text_chars.len() || !is_word_char(text_chars[end])));
        if whole_word_ok {
            matches.push(i..end);
        }
        // Skip past this candidate either way: after a match, and after a
        // whole-word rejection (overlapping candidates inside it cannot be
        // whole-word matches starting mid-word... they can only start at or
        // after `end` to have a clean left boundary from this candidate's
        // right side, so advancing to `end` stays correct and linear-ish).
        start = if whole_word_ok { end } else { i + 1 };
    }
    Ok(matches)
}

/// Replace every `matches` range in `text` with `replacement`, left to right.
/// Ranges must be non-overlapping and sorted, as [`find_matches`] returns.
pub fn apply_replacements(text: &str, matches: &[Range<usize>], replacement: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut cursor = 0usize;
    for range in matches {
        out.extend(&chars[cursor..range.start.min(chars.len())]);
        out.push_str(replacement);
        cursor = range.end.min(chars.len());
    }
    out.extend(&chars[cursor.min(chars.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(match_case: bool, regex: bool, whole_word: bool) -> SearchOptions {
        SearchOptions {
            match_case,
            regex,
            whole_word,
        }
    }

    #[test]
    fn finds_all_non_overlapping_matches() {
        let found = find_matches("ab abab ab", "ab", opts(true, false, false)).expect("search");
        assert_eq!(found, vec![0..2, 3..5, 5..7, 8..10]);
    }

    #[test]
    fn match_case_off_folds_ascii_and_unicode() {
        let found = find_matches("Foo fOO bar", "foo", opts(false, false, false)).expect("search");
        assert_eq!(found, vec![0..3, 4..7]);
        let none = find_matches("Foo fOO bar", "foo", opts(true, false, false)).expect("search");
        assert!(none.is_empty());
    }

    #[test]
    fn whole_word_requires_word_boundaries() {
        let text = "cat scatter cat_city cat";
        let found = find_matches(text, "cat", opts(true, false, true)).expect("search");
        assert_eq!(found, vec![0..3, 21..24]);
        let all = find_matches(text, "cat", opts(true, false, false)).expect("search");
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn empty_query_and_longer_query_match_nothing() {
        assert!(
            find_matches("abc", "", SearchOptions::default())
                .expect("search")
                .is_empty()
        );
        assert!(
            find_matches("ab", "abcd", SearchOptions::default())
                .expect("search")
                .is_empty()
        );
    }

    #[test]
    fn char_ranges_count_chars_not_bytes() {
        // 🎲 is one char (four bytes); matches are char ranges.
        let found = find_matches("a🎲b🎲b", "b", opts(true, false, false)).expect("search");
        assert_eq!(found, vec![2..3, 4..5]);
    }

    #[test]
    fn regex_mode_reports_unsupported() {
        assert_eq!(
            find_matches("abc", "a.c", opts(true, true, false)),
            Err(SearchError::RegexUnsupported)
        );
    }

    #[test]
    fn apply_replacements_rewrites_every_match() {
        let text = "one two one";
        let matches = find_matches(text, "one", opts(true, false, true)).expect("search");
        assert_eq!(apply_replacements(text, &matches, "1"), "1 two 1");
        assert_eq!(apply_replacements(text, &matches, ""), " two ");
    }
}
