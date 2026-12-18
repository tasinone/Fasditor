//! Small scanner for CSS-style color literals (`#rgb`, `#rgba`, `#rrggbb`,
//! `#rrggbbaa`, `rgb(...)` and `rgba(...)`) used for inline editor swatches.
//!
//! It only finds byte ranges on a single line; callers decide how to paint.

use crate::theme::Color;

/// One color literal found in a line. `start..end` are byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorLiteral {
    pub start: usize,
    pub end: usize,
    pub color: Color,
}

/// Find every supported color literal in `text`, left to right.
pub fn find_color_literals(text: &str) -> Vec<ColorLiteral> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'#'
            && hash_boundary(bytes, index)
            && let Some((end, color)) = parse_hex(bytes, index)
        {
            out.push(ColorLiteral {
                start: index,
                end,
                color,
            });
            index = end;
            continue;
        } else if (bytes[index] == b'r' || bytes[index] == b'R')
            && word_boundary(bytes, index)
            && let Some((end, color)) = parse_rgb(bytes, index)
        {
            out.push(ColorLiteral {
                start: index,
                end,
                color,
            });
            index = end;
            continue;
        }
        index += text[index..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    out
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `#fff` must not be the tail of an identifier or another `#`.
fn hash_boundary(bytes: &[u8], index: usize) -> bool {
    index == 0 || (!is_word_byte(bytes[index - 1]) && bytes[index - 1] != b'#')
}

/// `rgb(` must not be the tail of an identifier.
fn word_boundary(bytes: &[u8], index: usize) -> bool {
    index == 0 || !is_word_byte(bytes[index - 1])
}

/// A color literal must end at a boundary, not inside an identifier.
fn end_boundary(bytes: &[u8], index: usize) -> bool {
    index == bytes.len() || (!is_word_byte(bytes[index]) && bytes[index] != b'-')
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_pair(high: u8, low: u8) -> Option<u8> {
    Some(hex_digit(high)? * 16 + hex_digit(low)?)
}

fn parse_hex(bytes: &[u8], hash: usize) -> Option<(usize, Color)> {
    let mut end = hash + 1;
    while end < bytes.len() && hex_digit(bytes[end]).is_some() {
        end += 1;
    }
    if !end_boundary(bytes, end) {
        return None;
    }
    let digits = &bytes[hash + 1..end];
    let nibble = |index: usize| hex_digit(digits[index]).map(|value| value * 17);
    let color = match digits.len() {
        3 => Color {
            r: nibble(0)?,
            g: nibble(1)?,
            b: nibble(2)?,
            a: 255,
        },
        4 => Color {
            r: nibble(0)?,
            g: nibble(1)?,
            b: nibble(2)?,
            a: nibble(3)?,
        },
        6 => Color {
            r: hex_pair(digits[0], digits[1])?,
            g: hex_pair(digits[2], digits[3])?,
            b: hex_pair(digits[4], digits[5])?,
            a: 255,
        },
        8 => Color {
            r: hex_pair(digits[0], digits[1])?,
            g: hex_pair(digits[2], digits[3])?,
            b: hex_pair(digits[4], digits[5])?,
            a: hex_pair(digits[6], digits[7])?,
        },
        _ => return None,
    };
    Some((end, color))
}

fn starts_with_ignore_case(bytes: &[u8], index: usize, needle: &[u8]) -> bool {
    index + needle.len() <= bytes.len()
        && bytes[index..index + needle.len()]
            .iter()
            .zip(needle)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn parse_rgb(bytes: &[u8], start: usize) -> Option<(usize, Color)> {
    let name_len = if starts_with_ignore_case(bytes, start, b"rgba(") {
        5
    } else if starts_with_ignore_case(bytes, start, b"rgb(") {
        4
    } else {
        return None;
    };
    let inner_start = start + name_len;
    let mut close = inner_start;
    while close < bytes.len() && bytes[close] != b')' {
        if bytes[close] == b'(' || bytes[close] == b'\n' || bytes[close] == b'\r' {
            return None;
        }
        close += 1;
    }
    if close >= bytes.len() || !end_boundary(bytes, close + 1) {
        return None;
    }
    let inner = std::str::from_utf8(&bytes[inner_start..close]).ok()?;
    let tokens: Vec<&str> = inner
        .split(|ch: char| ch == ',' || ch == '/' || ch.is_ascii_whitespace())
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.len() != 3 && tokens.len() != 4 {
        return None;
    }
    let r = parse_channel(tokens[0])?;
    let g = parse_channel(tokens[1])?;
    let b = parse_channel(tokens[2])?;
    let a = match tokens.get(3) {
        Some(token) => parse_alpha(token)?,
        None => 255,
    };
    Some((close + 1, Color { r, g, b, a }))
}

fn parse_channel(token: &str) -> Option<u8> {
    if let Some(percent) = token.strip_suffix('%') {
        let value: f32 = percent.parse().ok()?;
        if !value.is_finite() || !(0.0..=100.0).contains(&value) {
            return None;
        }
        Some((value * 255.0 / 100.0).round() as u8)
    } else {
        let value: f32 = token.parse().ok()?;
        if !value.is_finite() || !(0.0..=255.0).contains(&value) {
            return None;
        }
        Some(value.round() as u8)
    }
}

fn parse_alpha(token: &str) -> Option<u8> {
    let value = if let Some(percent) = token.strip_suffix('%') {
        let percent: f32 = percent.parse().ok()?;
        if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
            return None;
        }
        percent / 100.0
    } else {
        let value: f32 = token.parse().ok()?;
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return None;
        }
        value
    };
    Some((value * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    #[test]
    fn finds_hex_literals() {
        let text = "#fff #ffff #112233 #11223380";
        let found = find_color_literals(text);
        assert_eq!(
            found
                .iter()
                .map(|literal| (literal.start, literal.end, literal.color))
                .collect::<Vec<_>>(),
            vec![
                (0, 4, rgb(255, 255, 255, 255)),
                (5, 10, rgb(255, 255, 255, 255)),
                (11, 18, rgb(0x11, 0x22, 0x33, 255)),
                (19, 28, rgb(0x11, 0x22, 0x33, 0x80)),
            ]
        );
    }

    #[test]
    fn finds_rgb_and_rgba_literals() {
        let text = "rgb(15, 205, 80) rgba(10,20,30,.5) rgb(100% 0% 50% / 25%)";
        let found = find_color_literals(text);
        assert_eq!(
            found
                .iter()
                .map(|literal| literal.color)
                .collect::<Vec<_>>(),
            vec![
                rgb(15, 205, 80, 255),
                rgb(10, 20, 30, 128),
                rgb(255, 0, 128, 64),
            ]
        );
        assert_eq!(found[0].start, 0);
        assert_eq!(&text[found[1].start..found[1].end], "rgba(10,20,30,.5)");
    }

    #[test]
    fn ignores_invalid_values_and_identifiers() {
        assert!(find_color_literals("#fffff").is_empty());
        assert!(find_color_literals("#ggg").is_empty());
        assert!(find_color_literals("#fff-extra").is_empty());
        assert!(find_color_literals("foo#fff").is_empty());
        assert!(find_color_literals("myrgb(1,2,3)").is_empty());
        assert!(find_color_literals("rgb(256, 0, 0)").is_empty());
        assert!(find_color_literals("rgba(0, 0, 0, 2)").is_empty());
        assert!(find_color_literals("rgb(1, 2)").is_empty());
        assert!(find_color_literals("rgb(1, 2, 3)tail").is_empty());
    }

    #[test]
    fn byte_offsets_survive_utf8_before_the_literal() {
        let text = "é #fff";
        let found = find_color_literals(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].start, 3);
        assert_eq!(&text[found[0].start..found[0].end], "#fff");
    }
}
