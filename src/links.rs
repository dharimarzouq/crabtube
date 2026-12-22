//! Fetches a YouTube video's stream links ahead of time.
//!
//! yt-dlp takes a few seconds to get them, so it is started while the user is
//! still choosing what to do, or while the track before is playing.

use crate::media::{Source, Video};
use crate::term;
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Links stop working after about six hours.
const FRESH: Duration = Duration::from_secs(3 * 3600);
/// After this long, let mpv have a go on its own.
const PATIENCE: Duration = Duration::from_secs(20);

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
    pub fn fetch(v: &Video) -> Option<Self> {
        if v.live || v.source != Source::YouTube || !term::on_path("yt-dlp") {
            return None;
        }
        Self::start("yt-dlp", &v.url)
    }

    fn start(program: &str, url: &str) -> Option<Self> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let file = std::env::temp_dir().join(format!("{}{n}.json", prefix()));
        let child = Command::new(program)
            .args(["-J", "--no-playlist", "--no-warnings", "--", url])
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

    /// Waits for the links, then returns the mpv argument that uses them. None
    /// if they didn't arrive or are too old: mpv then fetches its own.
    pub fn mpv_arg(&mut self) -> Option<String> {
        let asked = Instant::now();
        let status = loop {
            match self.child.try_wait().ok()? {
                Some(status) => break status,
                None if asked.elapsed() > PATIENCE => return None,
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        };
        (status.success() && self.started.elapsed() < FRESH)
            .then(|| format!("--ytdl-raw-options-append=load-info-json={}", self.file.display()))
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.file);
    }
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
        let mut ok = Links::start("true", "u").unwrap();
        let file = ok.file.clone();
        assert!(ok.mpv_arg().unwrap().ends_with(".json"));
        assert!(file.exists());
        drop(ok);
        assert!(!file.exists());

        assert_eq!(Links::start("false", "u").unwrap().mpv_arg(), None);
        assert!(Links::start("crabtube-no-such-program", "u").is_none());
    }
}
