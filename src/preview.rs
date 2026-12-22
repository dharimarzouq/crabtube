//! Preview panes. fzf runs `crabtube __preview <kind> <row>` for the
//! highlighted row; the row data comes from a file named in the environment.
//! Passing only a number through the shell means no quoting problems on any
//! platform, whatever a title or file name contains.

use crate::theme::{self, style};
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
    /// Rows: idx, title, thumb, duration, author, views, published.
    Search,
    /// Rows: idx, file name.
    Download,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Search => "search",
            Kind::Download => "download",
        }
    }
}

/// The --preview command line for fzf.
pub fn command(kind: Kind) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "crabtube".into());
    format!("{} {ARG} {} {{1}}", quote(&exe), kind.as_str())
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

/// Entry point for `crabtube __preview <kind> <row>`. Returns the exit code.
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
    // fzf's reported width includes the pane's border column, so a row drawn
    // that wide wraps onto a second line. Stay one column inside it.
    let (w, h) = (
        size("FZF_PREVIEW_COLUMNS", 80).saturating_sub(1).max(1),
        size("FZF_PREVIEW_LINES", 24),
    );

    match kind.as_str() {
        "search" => {
            // Room for a blank line, a title of up to 3 lines, channel and details.
            draw_thumbnail(Path::new(field(2)), w, h.saturating_sub(6));
            println!();
            println!("{}", style::bold(field(1)));
            println!("{}", style::accent(field(4)));
            let meta: Vec<&str> = [field(3), field(5), field(6)]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            println!("{}", style::muted(&meta.join("  ·  ")));
        }
        "download" => {
            let name = field(1);
            let mut meta = Path::new(name)
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_default();
            if let Ok(dir) = std::env::var(DIR_ENV) {
                let dir = Path::new(&dir);
                draw_thumbnail(&thumbnail_for(dir, name), w, h.saturating_sub(5));
                if let Ok(m) = std::fs::metadata(dir.join(name)) {
                    meta = format!("{meta}  ·  {}", file_size(m.len()));
                }
            }
            println!();
            println!("{}", style::bold(&display_name(name)));
            println!("{}", style::muted(&meta));
        }
        _ => return 2,
    }
    0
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

/// 12345678 -> "11.8 MB".
fn file_size(bytes: u64) -> String {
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
fn thumbnail_for(dir: &Path, file: &str) -> PathBuf {
    dir.join(Path::new(file).with_extension("jpg"))
}

/// Draws the thumbnail with chafa when it is installed (it is a little
/// sharper), otherwise with the built-in renderer.
fn draw_thumbnail(path: &Path, w: usize, h: usize) {
    if h == 0 || !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return;
    }
    if crate::term::on_path("chafa") {
        let drawn = Command::new("chafa")
            .arg("--align=left,top")
            .arg(format!("--size={w}x{h}"))
            .arg(path)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if drawn {
            return;
        }
    }
    if let Some(art) = crate::thumb::render(path, w, h) {
        use std::io::Write;
        let _ = std::io::stdout().lock().write_all(art.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_passes_only_the_index() {
        assert!(command(Kind::Search).ends_with(" __preview search {1}"));
        assert!(command(Kind::Download).ends_with(" __preview download {1}"));
    }

    #[test]
    fn describes_downloads() {
        assert_eq!(display_name("My__Video_1.mp4"), "My Video 1");
        assert_eq!(display_name("___.mp4"), "___.mp4");
        assert_eq!(file_size(12_345_678), "11.8 MB");
        assert_eq!(file_size(3 << 30), "3.0 GB");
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
            thumbnail_for(Path::new("d"), "My_Video.mp4"),
            Path::new("d").join("My_Video.jpg")
        );
    }
}
