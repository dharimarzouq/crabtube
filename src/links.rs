//! Fetches a YouTube video's stream links ahead of time.
//!
//! yt-dlp takes a few seconds to get them, so it is started while the user is
//! still choosing what to do, or while the track before is playing.
//!
//! mpv normally runs yt-dlp itself. When the links are ready it is told to run
//! CrabTube in yt-dlp's place, which answers at once from the saved file.

use crate::media::{Source, Video};
use crate::term;
use serde_json::Value;
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Links stop working after about six hours.
const FRESH: Duration = Duration::from_secs(3 * 3600);
/// After this long, let mpv have a go on its own.
const PATIENCE: Duration = Duration::from_secs(20);

/// Tell this binary that mpv is asking it for links: the saved file, and
/// which of the formats in it to use.
const FILE_ENV: &str = "CRABTUBE_LINKS";
const CHOICE_ENV: &str = "CRABTUBE_LINKS_CHOICE";

/// Which of the two formats that were fetched to play.
#[derive(Clone, Copy)]
pub enum Choice {
    Watch,
    Listen,
}

/// What mpv needs to use the links.
#[derive(Default)]
pub struct Ready {
    pub args: Vec<String>,
    pub env: Vec<(&'static str, String)>,
}

/// The arguments mpv gives yt-dlp, so that the answer is what it expects.
fn yt_dlp_args(format: &str) -> Vec<&str> {
    vec![
        "--no-warnings",
        "-J",
        "--flat-playlist",
        "--sub-format",
        "ass/srt/best",
        "--format",
        format,
        "--sub-langs",
        "all",
        "--write-srt",
        "--no-playlist",
        "--",
    ]
}

/// A yt-dlp run in the background. Dropping it stops yt-dlp and deletes the
/// file, so keep it until mpv exits.
pub struct Links {
    child: Child,
    file: PathBuf,
    started: Instant,
}

fn prefix() -> String {
    format!("crabtube-links-{}-", std::process::id())
}

impl Links {
    /// Starts fetching, if it is the kind of video this helps with.
    /// The formats are the ones Watch and Listen would ask for.
    pub fn fetch(v: &Video, watch: &str, listen: &str) -> Option<Self> {
        if v.live || v.source != Source::YouTube || !term::on_path("yt-dlp") {
            return None;
        }
        Self::start("yt-dlp", &format!("{watch},{listen}"), &v.url)
    }

    fn start(program: &str, formats: &str, url: &str) -> Option<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let file = std::env::temp_dir().join(format!("{}{n}.json", prefix()));
        let child = Command::new(program)
            .args(yt_dlp_args(formats))
            .arg(url)
            .stdin(Stdio::null())
            .stdout(File::create(&file).ok()?)
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(child) => Some(Links {
                child,
                file,
                started: Instant::now(),
            }),
            Err(_) => {
                let _ = std::fs::remove_file(&file);
                None
            }
        }
    }

    /// Waits for the links. None if they didn't arrive or are too old: mpv then
    /// fetches its own.
    pub fn ready(&mut self, choice: Choice) -> Option<Ready> {
        let asked = Instant::now();
        let status = loop {
            match self.child.try_wait().ok()? {
                Some(status) => break status,
                None if asked.elapsed() > PATIENCE => return None,
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        };
        if !status.success() || self.started.elapsed() > FRESH {
            return None;
        }
        let me = std::env::current_exe().ok()?;
        Some(Ready {
            args: vec![format!(
                "--script-opts-append=ytdl_hook-ytdl_path={}",
                me.display()
            )],
            env: vec![
                (FILE_ENV, self.file.to_string_lossy().into_owned()),
                (CHOICE_ENV, (choice as usize).to_string()),
            ],
        })
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Whether mpv started this process in yt-dlp's place.
pub fn asked() -> bool {
    std::env::var_os(FILE_ENV).is_some()
}

/// Answers mpv as yt-dlp would. Returns the exit code.
pub fn answer(args: &[String]) -> i32 {
    let file = std::env::var(FILE_ENV).unwrap_or_default();
    let choice = std::env::var(CHOICE_ENV).ok().and_then(|c| c.parse().ok());
    if usual_question(args)
        && let Some(info) = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .and_then(|info| pick(info, choice?))
    {
        println!("{info}");
        return 0;
    }
    // Options from the user's own mpv setup, or an answer that can't be used:
    // leave it to yt-dlp.
    Command::new("yt-dlp")
        .args(args)
        .status()
        .map_or(1, |s| s.code().unwrap_or(1))
}

/// Whether mpv asked for no more than what was fetched. The order varies.
fn usual_question(args: &[String]) -> bool {
    let format = args
        .iter()
        .position(|a| a == "--format")
        .and_then(|i| args.get(i + 1));
    let (Some(format), Some((_url, options))) = (format, args.split_last()) else {
        return false;
    };
    let mut asked: Vec<&str> = options.iter().map(String::as_str).collect();
    let mut usual = yt_dlp_args(format);
    asked.sort_unstable();
    usual.sort_unstable();
    asked == usual
}

/// The info as if only the chosen format had been asked for. yt-dlp lists what
/// each format resolved to under requested_downloads.
fn pick(mut info: Value, choice: usize) -> Option<Value> {
    let top = info.as_object_mut()?;
    let Some(Value::Array(mut found)) = top.remove("requested_downloads") else {
        return None;
    };
    // With one missing, there is no telling which is which.
    if found.len() != 2 || choice > 1 {
        return None;
    }
    top.remove("requested_formats");
    let Value::Object(chosen) = found.swap_remove(choice) else {
        return None;
    };
    // A single format has its url here, a pair has requested_formats.
    if !chosen.contains_key("url") && !chosen.contains_key("requested_formats") {
        return None;
    }
    top.remove("url");
    top.insert(
        "requested_downloads".into(),
        Value::Array(vec![chosen.clone().into()]),
    );
    top.extend(chosen);
    Some(info)
}

/// Deletes files that were still in use when their Links were dropped, as
/// happens on Windows when yt-dlp is stopped early.
pub fn cleanup() {
    let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for f in dir.flatten() {
        if f.file_name().to_string_lossy().starts_with(&prefix()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn success_failure_and_cleanup() {
        let mut ok = Links::start("true", "f", "u").unwrap();
        let file = ok.file.clone();
        assert!(ok.ready(Choice::Listen).unwrap().env[0].1.ends_with(".json"));
        assert!(file.exists());
        drop(ok);
        assert!(!file.exists());

        assert!(
            Links::start("false", "f", "u")
                .unwrap()
                .ready(Choice::Watch)
                .is_none()
        );
        assert!(Links::start("crabtube-no-such-program", "f", "u").is_none());
    }

    #[test]
    fn picks_the_chosen_format() {
        let info = serde_json::json!({
            "title": "t", "url": "audio", "format_id": "140",
            "requested_downloads": [
                {"format_id": "136+140", "requested_formats": [{"url": "v"}, {"url": "a"}]},
                {"format_id": "140", "url": "audio"},
            ],
        });
        let watch = pick(info.clone(), 0).unwrap();
        assert_eq!(watch["requested_formats"][0]["url"], "v");
        assert!(watch.get("url").is_none());
        assert_eq!(watch["title"], "t");
        let listen = pick(info.clone(), 1).unwrap();
        assert_eq!(listen["url"], "audio");
        assert!(listen.get("requested_formats").is_none());
        assert!(pick(serde_json::json!({"requested_downloads": [{"url": "a"}]}), 0).is_none());
    }

    #[test]
    fn answers_only_the_usual_question() {
        let mut args: Vec<String> = yt_dlp_args("best").iter().map(|s| s.to_string()).collect();
        args.push("https://x".into());
        assert!(usual_question(&args));
        args.insert(0, "--cookies-from-browser".into());
        assert!(!usual_question(&args));
        assert!(!usual_question(&[]));
    }
}
