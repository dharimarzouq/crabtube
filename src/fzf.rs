//! fzf drives every menu and list.

use crate::error::{AppError, Result};
use crate::term;
use crate::theme::{self, style};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Describes one fzf invocation.
#[derive(Default)]
pub struct FzfOpts {
    /// Where the user is, shown in the frame ("YouTube › cats").
    pub title: String,
    /// Text above the prompt.
    pub header: String,
    /// (key, what it does), shown at the bottom.
    pub hints: Vec<(&'static str, &'static str)>,
    /// Draw a compact centred card with room for this many rows, instead of
    /// filling the terminal.
    pub card: Option<usize>,
    /// Lines fed to fzf.
    pub input: String,
    /// Extra fzf flags.
    pub args: Vec<String>,
    /// Extra keys that end the session (reported in `key`).
    pub expect: Vec<&'static str>,
    /// Report the query text.
    pub print_query: bool,
    /// Extra environment for fzf and its preview.
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Default, PartialEq)]
pub struct FzfResult {
    /// The query, when `print_query` was set.
    pub query: String,
    /// The expect key that ended the session ("" for Enter).
    pub key: String,
    /// Selected lines.
    pub items: Vec<String>,
}

/// Runs fzf. Esc yields `Back` and Ctrl+C yields `Quit`; Ctrl+C is routed
/// through --expect so the two can be told apart.
pub fn run(o: FzfOpts) -> Result<FzfResult> {
    let mut expect = vec!["ctrl-c"];
    expect.extend(o.expect);
    let mut args = vec![
        "--ansi".to_string(),
        "--bind=esc:abort".into(),
        "--layout=reverse".into(),
        "--ellipsis=…".into(),
        "--pointer=▌".into(),
        format!("--expect={}", expect.join(",")),
        theme::fzf_colors(),
    ];
    args.extend(frame(&o.title, &o.header, &o.hints, o.card));
    if o.print_query {
        args.push("--print-query".into());
    }
    args.extend(o.args);

    let mut child = Command::new("fzf")
        .args(&args)
        .envs(o.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // fzf may draw its interface on stderr (older versions do whenever
        // stdout is not a terminal), so stderr must stay connected to the
        // terminal. Capturing it would hide the whole UI.
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("fzf: {e}"))?;

    // Feed input from another thread so a large list cannot deadlock against
    // fzf's output. A write error just means fzf finished early.
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = o.input;
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let output = child.wait_with_output().map_err(|e| format!("fzf: {e}"))?;
    let _ = writer.join();

    match output.status.code() {
        Some(0) | Some(1) => {}                  // 1 = no match: output is still valid
        Some(130) => return Err(AppError::Back), // Esc
        _ => {
            // Anything fzf complained about was printed to the terminal already.
            let msg = output.status.to_string();
            return Err(format!("fzf: {msg}").into());
        }
    }

    let res = parse_output(&String::from_utf8_lossy(&output.stdout), o.print_query);
    if res.key == "ctrl-c" {
        return Err(AppError::Quit);
    }
    Ok(res)
}

fn parse_output(stdout: &str, print_query: bool) -> FzfResult {
    let mut lines = stdout.trim_end_matches('\n').split('\n');
    let mut res = FzfResult::default();
    if print_query {
        res.query = lines.next().unwrap_or("").to_string();
    }
    res.key = lines.next().unwrap_or("").to_string();
    res.items = lines.filter(|l| !l.is_empty()).map(String::from).collect();
    res
}

/// Everything around the list: a rounded border carrying the title, the
/// header and the key hints.
fn frame(title: &str, header: &str, hints: &[(&str, &str)], card: Option<usize>) -> Vec<String> {
    let title = if title.is_empty() {
        " CrabTube ".to_string()
    } else {
        format!(" CrabTube › {title} ")
    };
    let hints = hints
        .iter()
        .map(|(key, does)| format!("{} {}", style::text(key), style::muted(does)))
        .collect::<Vec<_>>()
        .join(&style::border("  ·  "));

    let mut args = vec![
        "--border=rounded".to_string(),
        format!("--border-label={title}"),
        "--border-label-pos=3".into(),
        "--header-first".into(),
        "--padding=0,1".into(),
    ];
    let mut header = header.to_string();
    if at_least(0, 63) {
        args.push(format!("--footer={hints}"));
        args.push("--footer-border=none".into());
    } else if !hints.is_empty() {
        // No footers before 0.63: put the hints under the header instead.
        if !header.is_empty() {
            header.push_str("\n\n");
        }
        header.push_str(&hints);
    }
    // Newer versions draw a visible strip beside every row by default.
    if at_least(0, 66) {
        args.push("--gutter= ".into());
    }
    // Highlight the whole selected row, not just its text.
    if at_least(0, 52) {
        args.push("--highlight-line".into());
    }
    let header_rows = if header.is_empty() {
        0
    } else {
        header.push_str("\n ");
        header.lines().count()
    };
    if header_rows > 0 {
        args.push(format!("--header={header}"));
    }
    args.push(match card {
        // Border, prompt and hints take 4 rows; keep one spare.
        Some(rows) => card_margin(term::size(), rows + header_rows + 5),
        None => "--margin=0,1".into(),
    });
    args
}

const CARD_WIDTH: usize = 72;

/// The margin that centres a card of the given height.
fn card_margin((cols, rows): (usize, usize), height: usize) -> String {
    let x = (cols.saturating_sub(CARD_WIDTH) / 2).max(1);
    let y = rows.saturating_sub(height) / 2;
    format!("--margin={y},{x}")
}

/// Whether the installed fzf is at least this version, so newer options are
/// only used where they exist (Debian and Ubuntu ship 0.44).
fn at_least(major: u32, minor: u32) -> bool {
    static VERSION: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            Command::new("fzf")
                .arg("--version")
                .output()
                .ok()
                .and_then(|o| parse_version(&String::from_utf8_lossy(&o.stdout)))
        })
        .is_some_and(|v| v >= (major, minor))
}

/// The binding that redraws the preview when the terminal is resized. The
/// `resize` event needs fzf 0.46+; older versions get no binding.
pub fn resize_bind() -> Option<String> {
    at_least(0, 46).then(|| "--bind=resize:clear-screen+refresh-preview".to_string())
}

/// Parses "0.44.1 (debian)" into (0, 44).
fn parse_version(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.split_whitespace().next()?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// A bind that places the cursor on the n-th (0-based) row.
pub fn start_at(n: usize) -> String {
    format!("--bind=start:pos({})", n + 1)
}

/// One menu row: what `menu` returns, and what the user sees.
pub struct Item {
    pub key: String,
    pub label: String,
}

impl Item {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Item {
            key: key.into(),
            label: label.into(),
        }
    }

    /// A row with a coloured icon, a name and a dimmed detail in its own column.
    pub fn detailed(key: &str, icon: &str, name: &str, detail: &str) -> Self {
        Item::new(
            key,
            format!(
                "{icon}  {}  {}",
                style::text(&pad(name, 14)),
                style::muted(detail)
            ),
        )
    }
}

/// Shows a menu as a centred card and returns the chosen item's key.
pub fn menu(
    title: &str,
    header: String,
    back: &'static str,
    items: &[Item],
    current: &str,
) -> Result<String> {
    let mut args = vec![
        "--delimiter=\t".to_string(),
        "--with-nth=2..".into(),
        "--no-info".into(),
        "--prompt=❯ ".into(),
    ];
    if let Some(i) = items.iter().position(|i| i.key == current) {
        args.push(start_at(i));
    }
    let res = run(FzfOpts {
        title: title.into(),
        header,
        hints: vec![("↑↓", "move"), ("enter", "select"), ("esc", back)],
        card: Some(items.len()),
        input: items
            .iter()
            .map(|i| format!("{}\t{}\n", i.key, i.label))
            .collect(),
        args,
        ..Default::default()
    })?;
    let row = res.items.into_iter().next().ok_or(AppError::Back)?;
    Ok(row.split('\t').next().unwrap_or_default().to_string())
}

/// A menu of plain values with the current one marked.
pub fn pick(title: &str, choices: &[&str], current: &str) -> Result<String> {
    let items: Vec<Item> = choices
        .iter()
        .map(|&c| Item::new(c, choice(c, "", c == current)))
        .collect();
    menu(title, String::new(), "back", &items, current)
}

/// A row for a value that may be the one in use.
pub fn choice(name: &str, detail: &str, current: bool) -> String {
    let mark = if current {
        style::accent("●")
    } else {
        style::border("○")
    };
    format!("{mark}  {}  {detail}", style::text(&pad(name, 18)))
}

/// Asks for a line of text using fzf as the input box.
pub fn prompt_query(title: &str, initial: &str) -> Result<String> {
    let res = run(FzfOpts {
        title: title.into(),
        hints: vec![("enter", "search"), ("esc", "back")],
        card: Some(0),
        print_query: true,
        args: vec![
            "--disabled".into(),
            "--no-info".into(),
            "--prompt=Search ❯ ".into(),
            "--bind=enter:print-query".into(),
            format!("--query={initial}"),
        ],
        ..Default::default()
    })?;
    Ok(res.query.trim().to_string())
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

/// Makes a value safe for a tab-delimited, line-oriented fzf row.
pub fn clean_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_key_and_items() {
        let r = parse_output("cats\ntab\n3\tfoo\n", true);
        assert_eq!(r.query, "cats");
        assert_eq!(r.key, "tab");
        assert_eq!(r.items, vec!["3\tfoo"]);
    }

    #[test]
    fn parses_enter_with_no_query() {
        let r = parse_output("\nWatch\n", false);
        assert_eq!(r.key, "");
        assert_eq!(r.items, vec!["Watch"]);
    }

    #[test]
    fn parses_empty_output() {
        assert_eq!(parse_output("", true), FzfResult::default());
    }

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("0.44.1 (debian)"), Some((0, 44)));
        assert_eq!(parse_version("0.57.0 (0476a65)"), Some((0, 57)));
        assert_eq!(parse_version("garbage"), None);
    }

    #[test]
    fn pads_to_display_width() {
        assert_eq!(pad("abc", 5), "abc  ");
        assert_eq!(pad("abcdef", 4), "abc…");
        // Wide characters take two columns each.
        assert_eq!(pad("日本語", 4), "日… ");
        assert_eq!(pad("日本", 4), "日本");
    }

    #[test]
    fn centres_cards() {
        assert_eq!(card_margin((120, 40), 10), "--margin=15,24");
        assert_eq!(card_margin((40, 5), 10), "--margin=0,1");
    }

    #[test]
    fn cleans_fields() {
        assert_eq!(clean_field(" a\tb\nc\r "), "a b c");
    }
}
