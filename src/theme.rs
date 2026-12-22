//! A small, role-based palette. Every screen is built from these roles so a
//! theme swap never leaves a screen half-styled.

use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Theme {
    pub name: &'static str,
    pub accent: &'static str,
    pub secondary: &'static str,
    pub success: &'static str,
    pub warning: &'static str,
    pub danger: &'static str,
    pub text: &'static str,
    pub subtext: &'static str,
    pub border: &'static str,
}

macro_rules! theme {
    ($name:expr, $a:expr, $s:expr, $ok:expr, $w:expr, $d:expr, $t:expr, $st:expr, $b:expr) => {
        Theme {
            name: $name,
            accent: $a,
            secondary: $s,
            success: $ok,
            warning: $w,
            danger: $d,
            text: $t,
            subtext: $st,
            border: $b,
        }
    };
}

pub static THEMES: &[Theme] = &[
    theme!(
        "Slate", "#7C9EF5", "#A78BFA", "#34D399", "#FBBF24", "#F87171", "#E5E7EB", "#8B93A7", "#3A3F4B"
    ),
    theme!(
        "Tokyo Night",
        "#7AA2F7",
        "#BB9AF7",
        "#9ECE6A",
        "#E0AF68",
        "#F7768E",
        "#C0CAF5",
        "#6B7394",
        "#3B4261"
    ),
    theme!(
        "Catppuccin Mocha",
        "#89B4FA",
        "#CBA6F7",
        "#A6E3A1",
        "#F9E2AF",
        "#F38BA8",
        "#CDD6F4",
        "#7D8296",
        "#45475A"
    ),
    theme!(
        "Gruvbox", "#83A598", "#D3869B", "#B8BB26", "#FABD2F", "#FB4934", "#EBDBB2", "#9A8F73", "#504945"
    ),
    theme!(
        "Nord", "#88C0D0", "#B48EAD", "#A3BE8C", "#EBCB8B", "#BF616A", "#E5E9F0", "#8894AC", "#434C5E"
    ),
    theme!(
        "Dracula", "#8BE9FD", "#BD93F9", "#50FA7B", "#F1FA8C", "#FF5555", "#F8F8F2", "#7C87B3", "#44475A"
    ),
    theme!(
        "Rose Pine",
        "#C4A7E7",
        "#EBBCBA",
        "#9CCFD8",
        "#F6C177",
        "#EB6F92",
        "#E0DEF4",
        "#82809E",
        "#403D52"
    ),
    theme!(
        "Everforest",
        "#A7C080",
        "#83C092",
        "#A7C080",
        "#DBBC7F",
        "#E67E80",
        "#D3C6AA",
        "#8F9A88",
        "#4F585E"
    ),
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Makes `name` the active theme. Returns false if no such theme exists.
pub fn apply(name: &str) -> bool {
    match THEMES.iter().position(|t| t.name == name) {
        Some(i) => {
            CURRENT.store(i, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

pub fn current() -> &'static Theme {
    &THEMES[CURRENT.load(Ordering::Relaxed)]
}

pub fn names() -> Vec<&'static str> {
    THEMES.iter().map(|t| t.name).collect()
}

fn rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255);
    (p(0), p(2), p(4))
}

fn paint(hex: &str, bold: bool, s: &str) -> String {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return s.to_string();
    }
    let (r, g, b) = rgb(hex);
    let b1 = if bold { "1;" } else { "" };
    format!("\x1b[{b1}38;2;{r};{g};{b}m{s}\x1b[0m")
}

/// Styled text helpers, one per role.
pub mod style {
    use super::{current, paint};

    pub fn text(s: &str) -> String {
        paint(current().text, false, s)
    }
    pub fn muted(s: &str) -> String {
        paint(current().subtext, false, s)
    }
    pub fn bold(s: &str) -> String {
        paint(current().text, true, s)
    }
    pub fn accent(s: &str) -> String {
        paint(current().accent, true, s)
    }
    pub fn secondary(s: &str) -> String {
        paint(current().secondary, true, s)
    }
    pub fn border(s: &str) -> String {
        paint(current().border, false, s)
    }
    pub fn bar(s: &str) -> String {
        paint(current().accent, false, s)
    }
    pub fn success(s: &str) -> String {
        paint(current().success, false, s)
    }
    pub fn warning(s: &str) -> String {
        paint(current().warning, false, s)
    }
    pub fn danger(s: &str) -> String {
        paint(current().danger, true, s)
    }
}

impl Theme {
    /// The theme's main colours as a row of dots, for the theme picker.
    pub fn swatch(&self) -> String {
        [
            self.accent,
            self.secondary,
            self.success,
            self.warning,
            self.danger,
        ]
        .map(|c| paint(c, false, "●"))
        .join(" ")
    }
}

/// Maps the active theme onto fzf's --color option so the pickers match the
/// rest of the UI.
pub fn fzf_colors() -> String {
    let t = current();
    let pairs = [
        format!("fg:{}", t.text),
        "bg:-1".into(),
        format!("hl:{}", t.accent),
        format!("fg+:{}", t.text),
        format!("bg+:{}", t.border),
        format!("hl+:{}", t.accent),
        format!("info:{}", t.subtext),
        format!("prompt:{}", t.accent),
        format!("pointer:{}", t.accent),
        format!("marker:{}", t.secondary),
        format!("spinner:{}", t.secondary),
        format!("header:{}", t.subtext),
        format!("border:{}", t.border),
        format!("label:{}", t.accent),
        "gutter:-1".into(),
    ];
    format!("--color={}", pairs.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex() {
        assert_eq!(rgb("#7C9EF5"), (0x7c, 0x9e, 0xf5));
    }

    #[test]
    fn unknown_theme_is_rejected() {
        assert!(!apply("Nope"));
        assert!(names().contains(&"Nord"));
    }
}
