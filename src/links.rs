//! Fetches a YouTube video's stream links ahead of time.
//!
//! yt-dlp takes a few seconds to get them, so it is started for the first
//! search result, when a video's menu opens, and for the next track while one
//! is playing.
//!
//! mpv normally runs yt-dlp itself. When the links are ready it is told to run
//! CrabTube in yt-dlp's place, which answers at once from the saved file.
//!
//! Once YouTube suspects a bot, nothing more is fetched ahead of time: more
//! requests would only keep it suspicious.

use crate::media::{Source, Video};
use crate::term;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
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
/// Set if the links were asked for over IPv4, and so only work over it.
const IPV4_ENV: &str = "CRABTUBE_LINKS_IPV4";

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
fn yt_dlp_args(format: &str, ipv4: bool) -> Vec<&str> {
    let mut args = vec![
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
    ];
    if ipv4 {
        args.push("--force-ipv4");
    }
    args.push("--");
    args
}

/// How many videos' links to hold on to.
pub const KEPT: usize = 8;

/// Links in use stay alive even if the pool lets go of them.
pub type Shared = Rc<RefCell<Links>>;

/// The links fetched so far, oldest first, by video and formats.
#[derive(Default)]
pub struct Pool {
    kept: RefCell<Vec<(String, Shared)>>,
    refused: Cell<bool>,
}

/// Whether yt-dlp's error says that YouTube suspects a bot.
pub fn is_bot_check(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("not a bot") || e.contains("http error 429")
}

impl Pool {
    /// v's links: the ones already fetched or on their way, or else a new
    /// fetch. None if this isn't the kind of video it helps with. The formats
    /// are the ones Watch and Listen would ask for.
    pub fn get(&self, v: &Video, watch: &str, listen: &str, ipv4: bool) -> Option<Shared> {
        if v.live || v.source != Source::YouTube || !term::on_path("yt-dlp") {
            return None;
        }
        self.get_with("yt-dlp", &format!("{watch},{listen}"), ipv4, &v.url)
    }

    fn get_with(&self, program: &str, formats: &str, ipv4: bool, url: &str) -> Option<Shared> {
        let key = format!("{formats} {ipv4} {url}");
        self.look_for_refusals();
        let mut pool = self.kept.borrow_mut();
        if let Some(i) = pool.iter().position(|(k, _)| *k == key) {
            if pool[i].1.borrow_mut().usable() {
                return Some(pool[i].1.clone());
            }
            pool.remove(i);
        }
        if self.refused.get() {
            return None;
        }
        let links = Rc::new(RefCell::new(Links::start(program, formats, ipv4, url)?));
        if pool.len() >= KEPT {
            pool.remove(0);
        }
        pool.push((key, links.clone()));
        Some(links)
    }

    /// Lets go of everything, stopping what is still being fetched.
    pub fn clear(&self) {
        self.look_for_refusals();
        self.kept.borrow_mut().clear();
    }

    /// Starts afresh, after a change that may help with a refusal.
    pub fn reset(&self) {
        self.clear();
        self.refused.set(false);
    }

    /// Takes note of why a video didn't play.
    pub fn failed(&self, error: &str) {
        if is_bot_check(error) {
            self.refused.set(true);
        }
        self.clear(); // they may be why it failed
    }

    fn look_for_refusals(&self) {
        if self.kept.borrow().iter().any(|(_, l)| l.borrow_mut().refused()) {
            self.refused.set(true);
        }
    }
}

/// A yt-dlp run in the background. Dropping it stops yt-dlp and deletes the
/// file, so keep it until mpv exits.
pub struct Links {
    child: Child,
    file: PathBuf,
    errors: PathBuf,
    started: Instant,
    ipv4: bool,
}

fn prefix() -> String {
    format!("crabtube-links-{}-", std::process::id())
}

impl Links {
    /// Whether they are on their way, or arrived and still work.
    fn usable(&mut self) -> bool {
        let failed = matches!(self.child.try_wait(), Ok(Some(s)) if !s.success());
        !failed && self.started.elapsed() < FRESH
    }

    fn refused(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(s)) if !s.success())
            && std::fs::read(&self.errors).is_ok_and(|e| is_bot_check(&String::from_utf8_lossy(&e)))
    }

    fn start(program: &str, formats: &str, ipv4: bool, url: &str) -> Option<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let file = std::env::temp_dir().join(format!("{}{n}.json", prefix()));
        let errors = file.with_extension("log");
        let stderr = File::create(&errors).map_or_else(|_| Stdio::null(), Stdio::from);
        let child = Command::new(program)
            .args(yt_dlp_args(formats, ipv4))
            .arg(url)
            .stdin(Stdio::null())
            .stdout(File::create(&file).ok()?)
            .stderr(stderr)
            .spawn();
        match child {
            Ok(child) => Some(Links {
                child,
                file,
                errors,
                started: Instant::now(),
                ipv4,
            }),
            Err(_) => {
                let _ = std::fs::remove_file(&file);
                let _ = std::fs::remove_file(&errors);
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
        let mut env = vec![
            (FILE_ENV, self.file.to_string_lossy().into_owned()),
            (CHOICE_ENV, (choice as usize).to_string()),
        ];
        if self.ipv4 {
            env.push((IPV4_ENV, "1".into()));
        }
        Some(Ready {
            args: vec![format!(
                "--script-opts-append=ytdl_hook-ytdl_path={}",
                me.display()
            )],
            env,
        })
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_file(&self.errors);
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
    let ipv4 = std::env::var_os(IPV4_ENV).is_some();
    if usual_question(args, ipv4)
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
fn usual_question(args: &[String], ipv4: bool) -> bool {
    let format = args
        .iter()
        .position(|a| a == "--format")
        .and_then(|i| args.get(i + 1));
    let (Some(format), Some((_url, options))) = (format, args.split_last()) else {
        return false;
    };
    let mut asked: Vec<&str> = options.iter().map(String::as_str).collect();
    let mut usual = yt_dlp_args(format, ipv4);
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
        let mut ok = Links::start("true", "f", false, "u").unwrap();
        let file = ok.file.clone();
        assert!(ok.ready(Choice::Listen).unwrap().env[0].1.ends_with(".json"));
        assert!(file.exists());
        drop(ok);
        assert!(!file.exists());

        assert!(
            Links::start("false", "f", false, "u")
                .unwrap()
                .ready(Choice::Watch)
                .is_none()
        );
        assert!(Links::start("crabtube-no-such-program", "f", false, "u").is_none());
    }

    #[test]
    fn pool_reuses_and_replaces() {
        let pool = Pool::default();
        let a = pool.get_with("true", "f", false, "a").unwrap();
        assert!(Rc::ptr_eq(&a, &pool.get_with("true", "f", false, "a").unwrap()));
        assert!(!Rc::ptr_eq(
            &a,
            &pool.get_with("true", "other", false, "a").unwrap()
        ));

        // One that failed is fetched again.
        let bad = pool.get_with("false", "f", false, "b").unwrap();
        assert!(bad.borrow_mut().ready(Choice::Watch).is_none());
        assert!(!Rc::ptr_eq(
            &bad,
            &pool.get_with("true", "f", false, "b").unwrap()
        ));

        // Links in use outlive the pool's interest in them.
        for i in 0..KEPT {
            pool.get_with("true", "f", false, &i.to_string()).unwrap();
        }
        assert_eq!(pool.kept.borrow().len(), KEPT);
        assert!(a.borrow().file.exists());
        let file = a.borrow().file.clone();
        drop(a);
        assert!(!file.exists());
    }

    #[test]
    fn stops_when_youtube_suspects_a_bot() {
        use std::os::unix::fs::PermissionsExt;
        let script = std::env::temp_dir().join(format!("crabtube-bot-{}", std::process::id()));
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'ERROR: Sign in to confirm you\u{2019}re not a bot' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pool = Pool::default();
        let good = pool.get_with("true", "f", false, "good").unwrap();
        good.borrow_mut().ready(Choice::Watch).unwrap();
        // An ordinary failure doesn't stop it.
        let bad = pool.get_with("false", "f", false, "gone").unwrap();
        assert!(bad.borrow_mut().ready(Choice::Watch).is_none());
        let bot = pool
            .get_with(script.to_str().unwrap(), "f", false, "bot")
            .unwrap();
        assert!(bot.borrow_mut().ready(Choice::Watch).is_none());
        std::fs::remove_file(&script).unwrap();
        assert!(pool.get_with("true", "f", false, "new").is_none());
        // What already arrived still works, and a new search changes nothing.
        assert!(pool.get_with("true", "f", false, "good").is_some());
        pool.clear();
        assert!(pool.get_with("true", "f", false, "new").is_none());

        // The same when it was mpv that ran into it.
        let pool = Pool::default();
        pool.failed("mpv: exit code: 2\nSign in to confirm you?re not a bot");
        assert!(pool.get_with("true", "f", false, "new").is_none());
        pool.reset();
        assert!(pool.get_with("true", "f", true, "new").is_some());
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
        let mut args: Vec<String> = yt_dlp_args("best", false).iter().map(|s| s.to_string()).collect();
        args.push("https://x".into());
        assert!(usual_question(&args, false));
        // Links for one address don't work from the other.
        assert!(!usual_question(&args, true));
        args.insert(0, "--cookies-from-browser".into());
        assert!(!usual_question(&args, false));
        assert!(!usual_question(&[], false));
    }
}
