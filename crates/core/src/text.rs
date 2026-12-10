//! Line-ending utilities and the word-classification rule shared by movement and
//! deletion. Keeping the rule here means `unicode-segmentation` can replace it later
//! without touching either caller.

/// The two line terminators the editor understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`
    Lf,
    /// `\r\n`
    CrLf,
}

impl LineEnding {
    /// The literal characters this ending writes.
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }

    /// Number of chars this ending occupies in the rope.
    pub fn char_len(self) -> usize {
        match self {
            LineEnding::Lf => 1,
            LineEnding::CrLf => 2,
        }
    }
}

/// Pick the line ending used more often, treating a tie (and a file without any line
/// ending) as LF.
pub fn detect_line_ending(text: &str) -> LineEnding {
    let bytes = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            if index > 0 && bytes[index - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
        index += 1;
    }
    if crlf > lf {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    }
}

/// What one character counts as for word movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharClass {
    /// Letters, digits and underscore.
    Word,
    /// Any other non-whitespace character.
    Punctuation,
    /// Spaces, tabs, newlines and carriage returns.
    Whitespace,
}

/// Classify one char. This single function is the swap point for grapheme-correct
/// segmentation later.
pub(crate) fn classify(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punctuation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_write_their_chars() {
        assert_eq!(LineEnding::Lf.as_str(), "\n");
        assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
        assert_eq!(LineEnding::Lf.char_len(), 1);
        assert_eq!(LineEnding::CrLf.char_len(), 2);
    }

    #[test]
    fn classifies_word_punctuation_and_space() {
        assert_eq!(classify('a'), CharClass::Word);
        assert_eq!(classify('Z'), CharClass::Word);
        assert_eq!(classify('7'), CharClass::Word);
        assert_eq!(classify('_'), CharClass::Word);
        // Non-ASCII letters count as word characters.
        assert_eq!(classify('é'), CharClass::Word);
        assert_eq!(classify('世'), CharClass::Word);
        assert_eq!(classify('.'), CharClass::Punctuation);
        assert_eq!(classify('-'), CharClass::Punctuation);
        assert_eq!(classify(' '), CharClass::Whitespace);
        assert_eq!(classify('\n'), CharClass::Whitespace);
        assert_eq!(classify('\r'), CharClass::Whitespace);
    }
}
