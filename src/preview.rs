//! Preview panes. fzf runs `crabtube __preview <kind> <row>` for the
//! highlighted row; the row data comes from a file named in the environment.
//! Passing only a number through the shell means no quoting problems on any
//! platform, whatever a title or file name contains.

use crate::theme::{self, style};
use crate::ui;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The hidden first argument that turns the binary into the preview helper.
pub const ARG: &str = "__preview";
/// Environment variable naming the tab-separated rows file.
pub const ROWS_ENV: &str = "CRABTUBE_ROWS";
/// Environment variable naming the downloads directory.
pub const DIR_ENV: &str = "CRABTUBE_DIR";

/// Environment variable naming the theme, so previews match the menus.
pub const THEME_ENV: &str = "CRABTUBE_THEME";

#[derive(Clone, Copy)]
pub enum Kind {
    /// Rows: idx, title, thumb, duration, author, views, published, watched.
    Search,
    /// Rows: idx, file name.
    Download,
}

/// The --preview command line for fzf: the highlighted row's preview, set in
/// by `indent` columns.
pub fn command(kind: Kind, indent: usize) -> String {
    let kind = match kind {
        Kind::Search => "search",
        Kind::Download => "download",
    };
    format!("{} {ARG} {kind} {{1}} {indent}", program())
}

/// The --preview command for one fixed row: a large thumbnail and a summary,
/// for the menu of things to do with a video.
pub fn poster_command(row: usize) -> String {
    format!("{} {ARG} poster {row} 2", program())
}

/// Rows a poster has under its thumbnail.
pub const POSTER_TEXT_ROWS: usize = 4;

fn program() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "crabtube".into());
    quote(&exe)
}

/// Quotes the executable path for the shell fzf uses: $SHELL on Unix.
#[cfg(unix)]
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Quotes the executable path for cmd.exe, which fzf uses on Windows.
/// Windows paths cannot contain a double quote.
#[cfg(windows)]
fn quote(s: &str) -> String {
    format!("\"{s}\"")
}

/// Writes the rows fzf shows to a file the preview helper can read, and
/// returns the environment the helper needs.
pub fn rows_file(rows: &str) -> std::io::Result<Vec<(String, String)>> {
    let path = rows_path();
    std::fs::write(&path, rows)?;
    Ok(vec![
        (ROWS_ENV.into(), path.to_string_lossy().into_owned()),
        (THEME_ENV.into(), theme::current().name.into()),
    ])
}

fn rows_path() -> PathBuf {
    std::env::temp_dir().join(format!("crabtube-{}-rows.tsv", std::process::id()))
}

/// Deletes this process's rows file.
pub fn cleanup() {
    let _ = std::fs::remove_file(rows_path());
}

/// Entry point for `crabtube __preview <kind> <row> <indent>`. Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let (Some(kind), Some(idx)) = (args.first(), args.get(1).and_then(|s| s.parse::<usize>().ok())) else {
        return 2;
    };
    if let Ok(name) = std::env::var(THEME_ENV) {
        theme::apply(&name);
    }
    let rows = std::env::var(ROWS_ENV)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let Some(row) = find_row(&rows, idx) else {
        return 0;
    };
    let f: Vec<&str> = row.split('\t').collect();
    let field = |i: usize| f.get(i).copied().unwrap_or("");
    let size = |var: &str, default: usize| {
        std::env::var(var)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let indent: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    // fzf's reported width includes the pane's border column, so a row drawn
    // that wide wraps onto a second line. Stay one column inside it.
    let (w, h) = (
        size("FZF_PREVIEW_COLUMNS", 80).saturating_sub(1 + indent).max(1),
        size("FZF_PREVIEW_LINES", 24),
    );

    let mut lines: Vec<String> = Vec::new();
    match kind.as_str() {
        "search" => {
            let summary = |w: usize| {
                let mut text: Vec<String> = ui::wrap(field(1), w, 3).iter().map(|t| style::bold(t)).collect();
                text.push(style::accent(&ui::pad(field(4), w)));
                text.push(String::new());
                text.extend(details(field(3), field(5), field(6)));
                if !field(7).is_empty() {
                    text.push(detail("history", field(7)));
                }
                text
            };
            lines = beside_or_above(Path::new(field(2)), w, h, summary);
        }
        "poster" => {
            lines.extend(thumbnail(
                Path::new(field(2)),
                w,
                h.saturating_sub(POSTER_TEXT_ROWS),
            ));
            let meta: Vec<&str> = [field(3), field(5), field(6), field(7)]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            lines.push(String::new());
            lines.push(style::bold(&ui::pad(field(1), w)));
            lines.push(format!(
                "{}   {}",
                style::accent(field(4)),
                style::muted(&meta.join("   "))
            ));
        }
        "download" => {
            let name = field(1);
            let dir = std::env::var(DIR_ENV).unwrap_or_default();
            let path = Path::new(&dir).join(name);
            let summary = |w: usize| {
                let title = ui::wrap(&display_name(name), w, 3);
                let mut text: Vec<String> = title.iter().map(|t| style::bold(t)).collect();
                text.push(String::new());
                text.push(detail("type", &file_type(name)));
                text.push(detail("size", &file_size(&path)));
                text
            };
            lines = beside_or_above(&thumbnail_for(&path), w, h, summary);
        }
        _ => return 2,
    }
    let left = " ".repeat(indent);
    let text: String = lines.iter().map(|l| format!("{left}{l}\n")).collect();
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
    0
}

/// A thumbnail with text under it, or beside it when the pane is too short
/// for a decent picture on top. `text` gets the width it may use.
fn beside_or_above(image: &Path, w: usize, h: usize, text: impl Fn(usize) -> Vec<String>) -> Vec<String> {
    let below = text(w);
    let room = h.saturating_sub(below.len() + 1);
    if room >= 8 || w < 50 {
        let mut lines = thumbnail(image, w, room);
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(below);
        return lines;
    }
    let rows = h.saturating_sub(1);
    let cols = (rows * 32 / 9).min(w / 2);
    let art = thumbnail(image, cols, rows);
    if art.is_empty() {
        return below;
    }
    let text = text(w - cols - 3);
    let blank = " ".repeat(cols);
    (0..art.len().max(text.len()))
        .map(|r| {
            let left = art.get(r).unwrap_or(&blank);
            format!("{left}   {}", text.get(r).map_or("", String::as_str))
        })
        .collect()
}

/// A caption and its value, lined up with the others.
fn detail(name: &str, value: &str) -> String {
    format!("{}{}", style::muted(&ui::pad(name, 11)), style::text(value))
}

/// Length, views and date of a video, or audience and category of a stream.
fn details(duration: &str, views: &str, published: &str) -> Vec<String> {
    let live = duration == "LIVE";
    let count = views.split_whitespace().next().unwrap_or_default();
    let mut out = vec![if live {
        format!(
            "{}{}",
            style::muted(&ui::pad("status", 11)),
            style::danger("● LIVE")
        )
    } else {
        detail("length", duration)
    }];
    for (name, value) in [
        (if live { "watching" } else { "views" }, count),
        (if live { "category" } else { "uploaded" }, published),
    ] {
        if !value.is_empty() {
            out.push(detail(name, value));
        }
    }
    out
}

/// Downloads are saved with everything unusual turned into "_"; show spaces.
pub fn display_name(file: &str) -> String {
    let stem = Path::new(file).file_stem().unwrap_or_default().to_string_lossy();
    let words: Vec<&str> = stem.split(['_', ' ']).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        file.to_string()
    } else {
        words.join(" ")
    }
}

/// "a.mp4" -> "MP4".
pub fn file_type(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default()
}

/// The size of the file at `path`, or nothing if it can't be read.
pub fn file_size(path: &Path) -> String {
    std::fs::metadata(path).map_or(String::new(), |m| megabytes(m.len()))
}

/// 12345678 -> "11.8 MB".
fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

/// The row whose first column is idx.
fn find_row(rows: &str, idx: usize) -> Option<&str> {
    rows.lines()
        .find(|l| l.split('\t').next().and_then(|n| n.parse().ok()) == Some(idx))
}

/// The thumbnail yt-dlp saves next to a download: same stem, .jpg.
pub fn thumbnail_for(file: &Path) -> PathBuf {
    file.with_extension("jpg")
}

/// The thumbnail as lines, drawn by chafa when it is installed (it is a
/// little sharper), otherwise by the built-in renderer.
fn thumbnail(path: &Path, w: usize, h: usize) -> Vec<String> {
    if h == 0 || !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Vec::new();
    }
    let chafa = || {
        let out = Command::new("chafa")
            .args(["--align=left,top", "--format=symbols"])
            .arg(format!("--size={w}x{h}"))
            .arg(path)
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    crate::term::on_path("chafa")
        .then(chafa)
        .flatten()
        .or_else(|| crate::thumb::render(path, w, h))
        .map(|art| art.lines().map(String::from).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_passes_only_the_index() {
        assert!(command(Kind::Search, 3).ends_with(" __preview search {1} 3"));
        assert!(command(Kind::Download, 0).ends_with(" __preview download {1} 0"));
    }

    #[test]
    fn describes_downloads() {
        assert_eq!(display_name("My__Video_1.mp4"), "My Video 1");
        assert_eq!(display_name("___.mp4"), "___.mp4");
        assert_eq!(megabytes(12_345_678), "11.8 MB");
        assert_eq!(megabytes(3 << 30), "3.0 GB");
    }

    #[test]
    fn finds_rows_by_index() {
        let rows = "0\ta\n1\tb\tc\n";
        assert_eq!(find_row(rows, 1), Some("1\tb\tc"));
        assert_eq!(find_row(rows, 7), None);
    }

    #[test]
    fn thumbnail_next_to_download() {
        assert_eq!(
            thumbnail_for(&Path::new("d").join("My_Video.mp4")),
            Path::new("d").join("My_Video.jpg")
        );
    }
}
