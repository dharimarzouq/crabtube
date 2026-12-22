//! Drawing helpers shared by the menus, the previews and the player screen.

use crate::quotes::{self, Quote};
use crate::theme::{self, style};
use std::fmt::Write;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Two pixels per character: x body, o eyes, . mouth.
const CRAB: [&str; 12] = [
    "  xx          xx  ",
    " x  x        x  x ",
    " xx x        x xx ",
    "  xx  o    o  xx  ",
    "   x  x    x  x   ",
    "    xxxxxxxxxx    ",
    "  xxxxxxxxxxxxxx  ",
    " x xxxx....xxxx x ",
    "x  xxxxxxxxxxxx  x",
    "  x x xxxxxx x x  ",
    " x  x        x  x ",
    "                  ",
];

const WORDMARK: [&str; 3] = [
    "▄█▀▀▀ ██▀█▄ ▄█▀█▄ ██▀█▄ ▀▀██▀▀ ██ ██ ██▀█▄ ██▀▀▀",
    "██    ██▄█▀ ██▄██ ██▄█▀   ██   ██ ██ ██▄█▀ ██▄▄ ",
    "▀█▄▄▄ ██ ██ ██ ██ ██▄█▀   ██   ▀█▄█▀ ██▄█▀ ██▄▄▄",
];

/// The crab, the name and a quote, `width` columns wide at most: the crab
/// goes first when space is short, then the block letters and the quote.
pub fn logo(width: usize) -> String {
    let word = WORDMARK[0].width();
    if width < word {
        return style::gradient("CRABTUBE");
    }
    let mut side: Vec<String> = WORDMARK.map(style::gradient).into();
    side.push(String::new());
    side.extend(quote_lines(quotes::current(), word));
    if width < CRAB[0].len() + 4 + word {
        return side.join("\n");
    }
    let blank = " ".repeat(CRAB[0].len());
    (0..side.len().max(CRAB.len() / 2))
        .map(|r| {
            let crab = if r < CRAB.len() / 2 {
                crab_row(r)
            } else {
                blank.clone()
            };
            format!("{crab}    {}", side.get(r).map_or("", String::as_str))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The words, then who said them and when, like a chapter title.
fn quote_lines(q: &Quote, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = wrap(&format!("“{}”", q.text), width, 2)
        .iter()
        .map(|l| style::text(l))
        .collect();
    lines.push(format!(
        "{}{}",
        style::warning(&format!("— {}", q.who.to_uppercase())),
        style::muted(&format!("  ·  {}", q.when))
    ));
    lines
}

fn crab_row(row: usize) -> String {
    let t = theme::current();
    let body = theme::mix(t.danger, t.warning, 0.25);
    let mouth = theme::mix(t.danger, t.border, 0.6);
    let eyes = theme::rgb(t.text);
    let colour = |c: u8| match c {
        b'x' => Some(body),
        b'o' => Some(eyes),
        b'.' => Some(mouth),
        _ => None,
    };
    let (top, bottom) = (CRAB[row * 2].as_bytes(), CRAB[row * 2 + 1].as_bytes());
    top.iter()
        .zip(bottom)
        .map(|(&a, &b)| match (colour(a), colour(b)) {
            (Some(a), Some(b)) if a == b => theme::paint_rgb(a, false, "█"),
            (Some(a), Some(b)) => theme::paint_on(a, b, "▀"),
            (Some(a), None) => theme::paint_rgb(a, false, "▀"),
            (None, Some(b)) => theme::paint_rgb(b, false, "▄"),
            (None, None) => " ".into(),
        })
        .collect()
}

/// "YouTube / lofi hip hop", the last part standing out.
pub fn crumbs(parts: &[&str]) -> String {
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i + 1 < parts.len() {
            let _ = write!(out, "{}{}", style::muted(p), style::border(" / "));
        } else {
            out.push_str(&style::bold(p));
        }
    }
    out
}

/// "enter select    esc back", for the line at the bottom of a screen.
pub fn hints(hints: &[(&str, &str)]) -> String {
    hints
        .iter()
        .map(|(key, does)| format!("{} {}", style::bold(key), style::muted(does)))
        .collect::<Vec<_>>()
        .join("    ")
}

/// Cuts or pads s to exactly `width` terminal columns.
pub fn pad(s: &str, width: usize) -> String {
    if s.width() <= width {
        return format!("{s}{}", " ".repeat(width - s.width()));
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(c);
        used += w;
    }
    format!("{out}…{}", " ".repeat(width.saturating_sub(used + 1)))
}

/// Wraps s at spaces into at most `max` lines of `width` columns, ending
/// with "…" if there is more.
pub fn wrap(s: &str, width: usize, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut words = s.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let fits = lines
            .last()
            .is_some_and(|l| l.width() + 1 + word.width() <= width);
        if fits {
            let last = lines.last_mut().expect("a line that fits");
            last.push(' ');
            last.push_str(word);
        } else if lines.len() < max {
            lines.push(word.to_string());
        } else if let Some(last) = lines.last_mut() {
            // Out of lines: run on, so that pad() below cuts it with "…".
            last.push(' ');
            last.push_str(word);
            last.extend(words.by_ref().flat_map(|w| [" ", w]));
        }
    }
    for l in &mut lines {
        if l.width() > width {
            *l = pad(l, width).trim_end().to_string();
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_to_display_width() {
        assert_eq!(pad("abc", 5), "abc  ");
        assert_eq!(pad("abcdef", 4), "abc…");
        // Wide characters take two columns each.
        assert_eq!(pad("日本語", 4), "日… ");
        assert_eq!(pad("日本", 4), "日本");
    }

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("one two three", 7, 3), ["one two", "three"]);
        assert_eq!(wrap("one two three four", 7, 1), ["one tw…"]);
        assert_eq!(wrap("abcdefghij", 5, 2), ["abcd…"]);
        assert!(wrap("", 5, 2).is_empty());
    }

    #[test]
    fn logo_art_is_even() {
        assert!(CRAB.iter().all(|r| r.len() == CRAB[0].len()));
        assert!(WORDMARK.iter().all(|r| r.width() == WORDMARK[0].width()));
        assert!(logo(100).lines().count() >= 6);
        assert!(!logo(60).contains(&crab_row(2)));
        assert_eq!(logo(20).lines().count(), 1);
    }

    #[test]
    fn quotes_fit_beside_the_crab() {
        let width = WORDMARK[0].width();
        for q in quotes::QUOTES {
            let lines = wrap(&format!("“{}”", q.text), width, 2);
            assert!(!lines.last().unwrap().ends_with('…'), "too long: {}", q.text);
            assert!(q.who.width() + q.when.width() + 7 <= width, "{}", q.who);
        }
    }
}
