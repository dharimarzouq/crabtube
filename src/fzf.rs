//! fzf drives every menu and list.

use crate::error::{AppError, Result};
use crate::theme;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Describes one fzf invocation.
#[derive(Default)]
pub struct FzfOpts {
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
        "--margin=1,3".into(),
        format!("--expect={}", expect.join(",")),
        theme::fzf_colors(),
    ];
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

/// The binding that redraws the preview when the terminal is resized. The
/// `resize` event needs fzf 0.46+, so older versions (e.g. Debian/Ubuntu's
/// 0.44) get no binding rather than an error.
pub fn resize_bind() -> Option<String> {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    let ok = *SUPPORTED.get_or_init(|| {
        Command::new("fzf")
            .arg("--version")
            .output()
            .ok()
            .and_then(|o| parse_version(&String::from_utf8_lossy(&o.stdout)))
            .is_some_and(|v| v >= (0, 46))
    });
    ok.then(|| "--bind=resize:clear-screen+refresh-preview".to_string())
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

/// Shows a single-column menu and returns the chosen row.
pub fn pick<S: AsRef<str>>(title: &str, choices: &[S], current: &str) -> Result<String> {
    let mut args = vec![
        "--layout=reverse".to_string(),
        "--no-info".into(),
        format!("--prompt={title} > "),
    ];
    if let Some(i) = choices.iter().position(|c| c.as_ref() == current) {
        args.push(start_at(i));
    }
    let input = choices.iter().map(|c| c.as_ref()).collect::<Vec<_>>().join("\n");
    let res = run(FzfOpts {
        input,
        args,
        ..Default::default()
    })?;
    res.items.into_iter().next().ok_or(AppError::Back)
}

/// Asks for a line of text using fzf as the input box.
pub fn prompt_query(prompt: &str, initial: &str) -> Result<String> {
    let res = run(FzfOpts {
        print_query: true,
        args: vec![
            "--disabled".into(),
            "--layout=reverse".into(),
            "--no-info".into(),
            format!("--prompt={prompt} > "),
            "--bind=enter:print-query".into(),
            format!("--query={initial}"),
        ],
        ..Default::default()
    })?;
    Ok(res.query.trim().to_string())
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
    fn cleans_fields() {
        assert_eq!(clean_field(" a\tb\nc\r "), "a b c");
    }
}
