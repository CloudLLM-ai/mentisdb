//! Text as it goes on the screen. Widths are screen columns: a wide character,
//! such as most CJK letters and emoji, takes two.

use ratatui::{style::Style, text::Span};

/// `text` with control and bidirectional formatting characters replaced, so
/// that stored content cannot move the cursor, recolour or reorder the screen.
pub(super) fn plain(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
            {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// `path` with the home directory written as `~`.
pub(super) fn home_relative(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// `text` as one plain line: each run of white space becomes a space.
pub(super) fn one_line(text: &str) -> String {
    plain(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Columns `text` takes.
fn columns(text: &str) -> usize {
    Span::raw(text).width()
}

/// The longest start of `text` that fits in `width` columns, never splitting
/// what is drawn as one character.
fn head(text: &str, width: usize) -> &str {
    let mut used = 0;
    let mut end = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
        used += columns(grapheme.symbol);
        if used > width {
            break;
        }
        end += grapheme.symbol.len();
    }
    &text[..end]
}

/// Bytes of the first thing drawn as one character in `text`.
fn first_character(text: &str) -> usize {
    Span::raw(text)
        .styled_graphemes(Style::default())
        .next()
        .map_or(text.len(), |grapheme| grapheme.symbol.len())
}

/// `text`, which holds no control characters, cut to `width` columns, ending
/// in `…` when something was cut.
pub(super) fn fit(text: &str, width: usize) -> String {
    if columns(text) <= width {
        return text.to_string();
    }
    match width {
        0 => String::new(),
        _ => format!("{}…", head(text, width - 1)),
    }
}

/// `text`, which holds no control characters, cut to `width` columns, starting
/// with `…` when something was cut: the end of what is being typed.
pub(super) fn fit_end(text: &str, width: usize) -> String {
    if columns(text) <= width {
        return text.to_string();
    }
    let kept = text
        .char_indices()
        .rev()
        .map(|(start, _)| &text[start..])
        .take_while(|end| columns(end) < width)
        .last()
        .unwrap_or("");
    match width {
        0 => String::new(),
        _ => format!("…{kept}"),
    }
}

/// `text`, which holds no control characters, broken into lines of at most
/// `width` columns, at spaces where it can be. A width under two takes a wide
/// character as two.
pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(2);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for mut word in text.split_whitespace() {
        if used > 0 && used + 1 + columns(word) > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        loop {
            // Only the start is measured: measuring all that is left for every
            // line is slow for a long word.
            let cut = match head(word, width).len() {
                cut if cut == word.len() => break,
                // A character wider than the line takes a line of its own.
                0 => first_character(word),
                cut => cut,
            };
            let (start, rest) = word.split_at(cut);
            lines.push(start.to_string());
            word = rest;
        }
        if used > 0 {
            line.push(' ');
            used += 1;
        }
        used += columns(word);
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{columns, fit, fit_end, plain, wrap};

    /// Cut text ends in a mark and stays within its columns, with a wide
    /// character at the cut left out whole.
    #[test]
    fn fit_counts_columns() {
        assert_eq!(fit("memory", 6), "memory");
        assert_eq!(fit("memory", 4), "mem…");
        assert_eq!(fit("記憶装置", 8), "記憶装置");
        assert_eq!(fit("記憶装置", 6), "記憶…");
        assert_eq!(fit("記憶装置", 5), "記憶…");
        assert_eq!(fit("a記憶", 3), "a…");
        assert_eq!(fit("記憶", 0), "");
    }

    /// Text cut at its start keeps its end within the columns.
    #[test]
    fn fit_end_keeps_the_end() {
        assert_eq!(fit_end("memory", 6), "memory");
        assert_eq!(fit_end("memory", 4), "…ory");
        assert_eq!(fit_end("記憶装置", 5), "…装置");
        assert_eq!(fit_end("記憶装置", 4), "…置");
        assert_eq!(fit_end("記憶", 1), "…");
        assert_eq!(fit_end("記憶", 0), "");
    }

    /// Breaking a long word takes time in proportion to its length.
    #[test]
    fn a_long_word_wraps_quickly() {
        let word = "記".repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(wrap(&word, 10).len(), 40_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    /// Wrapped lines stay within their columns and lose nothing.
    #[test]
    fn wrap_counts_columns() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("記憶 装置", 5), ["記憶", "装置"]);
        assert_eq!(wrap("a記憶装置", 4), ["a記", "憶装", "置"]);
        assert_eq!(wrap("🧠🧠🧠", 1), ["🧠", "🧠", "🧠"]);
        for width in 2..9 {
            let lines = wrap("思考の鎖 keeps 🧠 memory 長い言葉です", width);
            assert!(lines.iter().all(|line| columns(line) <= width), "{lines:?}");
            assert_eq!(
                lines.concat().replace(' ', ""),
                "思考の鎖keeps🧠memory長い言葉です"
            );
        }
    }

    /// A character that cannot fit still ends the wrapping.
    #[test]
    fn a_character_wider_than_the_line_gets_its_own() {
        // U+17D8 takes three columns.
        assert_eq!(columns("\u{17d8}"), 3);
        assert_eq!(wrap("\u{17d8}\u{17d8}a", 2), ["\u{17d8}", "\u{17d8}", "a"]);
    }

    /// Every bidirectional control is replaced.
    #[test]
    fn plain_replaces_bidirectional_marks() {
        let marks = "\u{061C}\u{200E}\u{200F}\u{202A}\u{202E}\u{2066}\u{2069}\u{1b}";
        assert_eq!(plain(marks), "?".repeat(8));
        assert_eq!(plain("記憶 🧠"), "記憶 🧠");
    }
}
