//! fzf drives every menu and list.

use crate::error::{AppError, Result};
use crate::term;
use crate::theme::{self, style};
use crate::ui::{self, pad};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use unicode_width::UnicodeWidthStr;

/// Describes one fzf invocation.
#[derive(Default)]
pub struct FzfOpts {
    /// Where the user is ("YouTube", "cats"), shown as the prompt.
    pub crumbs: Vec<String>,
    /// Shown above the prompt.
    pub banner: String,
    /// Column captions, between the prompt and the list.
    pub captions: String,
    /// (key, what it does), shown at the bottom.
    pub hints: Vec<(&'static str, &'static str)>,
    /// Draw a compact centred block with room for this many rows (list and
    /// preview), instead of filling the terminal.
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
    expect.extend(&o.expect);
    let mut args = vec![
        "--ansi".to_string(),
        "--bind=esc:abort".into(),
        "--layout=reverse".into(),
        "--pointer=▌".into(),
        format!("--expect={}", expect.join(",")),
        theme::fzf_colors(),
    ];
    args.extend(frame(&o));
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

/// Everything around the list: where you are as the prompt, a banner or
/// column captions, and one line at the bottom carrying the key hints. The
/// hints are a border label, which works on every fzf version (footers need
/// 0.63).
fn frame(o: &FzfOpts) -> Vec<String> {
    let crumbs: Vec<&str> = o.crumbs.iter().map(String::as_str).collect();
    let gap = if crumbs.is_empty() { "" } else { "  " };
    let mut args = vec![
        format!("--prompt={}{}{gap}", style::accent("❯ "), ui::crumbs(&crumbs)),
        "--border=bottom".into(),
        format!("--border-label= {} ", ui::hints(&o.hints)),
        "--border-label-pos=3:bottom".into(),
        "--no-separator".into(),
        "--no-scrollbar".into(),
        "--padding=0,0,1,0".into(),
    ];
    let header = if o.banner.is_empty() {
        format!(" \n{}", o.captions).trim_end_matches('\n').to_string()
    } else {
        args.push("--header-first".into());
        format!("{}\n ", o.banner)
    };
    let header_rows = header.lines().count();
    args.push(format!("--header={header}"));
    // Newer versions draw a visible strip beside every row by default.
    if at_least(0, 66) {
        args.push("--gutter= ".into());
    }
    // Highlight the whole selected row, not just its text.
    if at_least(0, 52) {
        args.push("--highlight-line".into());
    }
    args.push(match o.card {
        // The prompt, bottom padding and border take 3 rows.
        Some(rows) => card_margin(term::size(), rows + header_rows + 3),
        None => "--margin=1,2,0,2".into(),
    });
    args
}

/// Columns a card takes, and those left for text beside the pointer.
const CARD_WIDTH: usize = 76;
pub const CARD_TEXT: usize = CARD_WIDTH - 4;

/// The margin that centres a card of the given height.
fn card_margin((cols, rows): (usize, usize), height: usize) -> String {
    let x = (cols.saturating_sub(CARD_WIDTH) / 2).max(1);
    let y = rows.saturating_sub(height) / 2;
    format!("--margin={y},{x}")
}

/// Whether the installed fzf is at least this version, so newer options are
/// only used where they exist (Debian and Ubuntu ship 0.44).
pub fn at_least(major: u32, minor: u32) -> bool {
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
/// Newer fzf versions reach `start` before they have any rows, so wait for `load`.
pub fn start_at(n: usize) -> String {
    format!("--bind=load:pos({})", n + 1)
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

    /// A row with what it does beside the name, and its state on the right.
    pub fn detailed(key: &str, name: &str, about: &str, state: &str) -> Self {
        let room = CARD_TEXT.min(term::size().0.saturating_sub(6)).saturating_sub(16);
        let about = pad(about, room.saturating_sub(state.width()));
        Item::new(
            key,
            format!(
                "{}  {}{}",
                style::text(&pad(name, 14)),
                style::muted(&about),
                style::bar(state)
            ),
        )
    }

    /// A row for a value that may be the one in use.
    pub fn choice(name: &str, detail: &str, current: bool) -> Self {
        let mark = if current {
            style::accent("●")
        } else {
            style::border("○")
        };
        Item::new(name, format!("{mark}  {}  {detail}", style::text(&pad(name, 18))))
    }
}

/// The command, its height, and its environment.
pub type MenuPreview = (String, usize, Vec<(String, String)>);

/// A centred menu.
#[derive(Default)]
pub struct Menu<'a> {
    pub crumbs: Vec<String>,
    pub banner: String,
    /// What Esc does.
    pub back: &'static str,
    pub items: &'a [Item],
    /// The key of the row to start on.
    pub current: &'a str,
    /// A preview above the menu.
    pub preview: Option<MenuPreview>,
}

impl Menu<'_> {
    /// Shows the menu and returns the chosen item's key.
    pub fn show(self) -> Result<String> {
        let mut args = vec![
            "--delimiter=\t".to_string(),
            "--with-nth=2..".into(),
            "--no-info".into(),
        ];
        if let Some(i) = self.items.iter().position(|i| i.key == self.current) {
            args.push(start_at(i));
        }
        let mut rows = self.items.len();
        let mut env = Vec::new();
        if let Some((command, height, vars)) = self.preview {
            args.push(format!("--preview={command}"));
            args.push(format!("--preview-window=up,{height},border-none"));
            rows += height;
            env = vars;
        }
        let res = run(FzfOpts {
            crumbs: self.crumbs,
            banner: self.banner,
            hints: vec![("↑↓", "move"), ("enter", "select"), ("esc", self.back)],
            card: Some(rows),
            input: self
                .items
                .iter()
                .map(|i| format!("{}\t{}\n", i.key, i.label))
                .collect(),
            args,
            env,
            ..Default::default()
        })?;
        let row = res.items.into_iter().next().ok_or(AppError::Back)?;
        Ok(row.split('\t').next().unwrap_or_default().to_string())
    }
}

/// A menu of plain values with the current one marked.
pub fn pick(crumbs: Vec<String>, choices: &[&str], current: &str) -> Result<String> {
    let items: Vec<Item> = choices
        .iter()
        .map(|&c| Item::choice(c, "", c == current))
        .collect();
    Menu {
        crumbs,
        back: "back",
        items: &items,
        current,
        ..Default::default()
    }
    .show()
}

/// Asks for a line of text using fzf as the input box.
pub fn prompt_query(prompt: &str, initial: &str) -> Result<String> {
    let res = run(FzfOpts {
        crumbs: vec![prompt.into()],
        hints: vec![("enter", "search"), ("esc", "back")],
        card: Some(0),
        print_query: true,
        args: vec![
            "--disabled".into(),
            "--no-info".into(),
            "--bind=enter:print-query".into(),
            format!("--query={initial}"),
        ],
        ..Default::default()
    })?;
    Ok(res.query.trim().to_string())
}

/// Makes a value safe for a tab-delimited, line-oriented fzf row.
pub fn clean_field(s: &str) -> String {
    // Terminals disagree on how wide U+FE0F ("draw as emoji") makes the
    // character before it, which would knock columns out of line.
    s.replace(['\t', '\n', '\r'], " ")
        .replace('\u{fe0f}', "")
        .trim()
        .to_string()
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
    fn centres_cards() {
        assert_eq!(card_margin((120, 40), 10), "--margin=15,22");
        assert_eq!(card_margin((40, 5), 10), "--margin=0,1");
    }

    #[test]
    fn cleans_fields() {
        assert_eq!(clean_field(" a\tb\nc\r "), "a b c");
        assert_eq!(clean_field("❄\u{fe0f} snow"), "❄ snow");
    }
}
