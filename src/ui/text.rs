//! Text that comes from the router is untrusted and may hold control codes or wide characters.
//! Everything here measures in terminal cells, not in characters.

use ratatui::{style::Style, text::Span};

/// Splits text into what a person sees as single characters. Control characters are left out.
pub fn graphemes(text: &str) -> Vec<&str> {
    let span = Span::raw(text);
    let mut rest = text;
    let mut parts = Vec::with_capacity(text.len());
    for grapheme in span.styled_graphemes(Style::new()) {
        if let Some(at) = rest.find(grapheme.symbol) {
            let end = at + grapheme.symbol.len();
            parts.push(&rest[at..end]);
            rest = &rest[end..];
        }
    }
    parts
}

pub fn grapheme_width(grapheme: &str) -> usize {
    match grapheme.as_bytes() {
        [byte] => usize::from(!byte.is_ascii_control()),
        _ => Span::raw(grapheme).width(),
    }
}

pub fn width(text: &str) -> usize {
    if text.is_ascii() {
        return text.bytes().filter(|byte| !byte.is_ascii_control()).count();
    }
    graphemes(text).into_iter().map(grapheme_width).sum()
}

/// Removes everything that could move the cursor, start an escape sequence or reorder text.
/// Line breaks survive.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' => Some(c),
            '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
            c if c.is_control() => None,
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
            '\u{200b}' | '\u{feff}' => None,
            c => Some(c),
        })
        .collect()
}

pub fn clean_line(text: &str) -> String {
    clean(text).replace('\n', " ").trim().to_owned()
}

/// Shortens text to `max` cells, ending in `…` when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for grapheme in graphemes(text) {
        used += grapheme_width(grapheme);
        if used >= max {
            break;
        }
        out.push_str(grapheme);
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// Wraps at spaces, and inside a word only when the word alone is too long.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let max = max.max(2);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split(' ') {
            let word_width = width(word);
            if used > 0 && used + 1 + word_width > max {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            if used > 0 {
                line.push(' ');
                used += 1;
            }
            if word_width <= max {
                line.push_str(word);
                used += word_width;
                continue;
            }
            for grapheme in graphemes(word) {
                let cells = grapheme_width(grapheme);
                if used + cells > max {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push_str(grapheme);
                used += cells;
            }
        }
        lines.push(line);
    }
    lines
}

/// `1 device`, `6 devices`.
pub fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

pub fn duration(seconds: u64) -> String {
    format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60)
}

pub fn megabits(bytes_per_second: f64) -> f64 {
    bytes_per_second * 8.0 / 1_000_000.0
}

/// A rate in Mbps, given in bytes per second. Large rates drop the decimal to keep their column.
pub fn rate(bytes_per_second: f64) -> String {
    let value = megabits(bytes_per_second);
    if value < 1000.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

pub fn gigabytes(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

/// A limit in GB without a needless `.0`.
pub fn limit(gb: f64) -> String {
    if gb.fract() == 0.0 {
        format!("{gb:.0}")
    } else {
        format!("{gb:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_codes_and_reordering_marks_are_removed() {
        assert_eq!(clean("a\x1b[31mb\u{9b}c\r\nd"), "a[31mbc\nd");
        assert_eq!(clean_line("\u{202e}evil\tname\n"), "evil name");
    }

    #[test]
    fn widths_count_cells() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("家庭"), 4);
        assert_eq!(width("ሰላም"), 3);
        assert_eq!(width("📱x"), 3);
    }

    #[test]
    fn clipping_never_exceeds_the_limit() {
        assert_eq!(clip("hello", 5), "hello");
        assert_eq!(clip("hello!", 5), "hell…");
        assert_eq!(clip("家庭网络", 5), "家庭…");
        assert_eq!(clip("家庭网络", 4), "家…");
        for max in 0..9 {
            assert!(width(&clip("家庭📱网络", max)) <= max);
        }
    }

    #[test]
    fn wrapping_breaks_long_words_only_when_needed() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh ij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 9), ["a", "", "b"]);
        assert!(wrap("家庭网络家庭网络", 5).iter().all(|l| width(l) <= 5));
    }
}
