//! What was watched, and how far, so it can be found and resumed.
//!
//! Kept in one JSON file next to the config file and sent nowhere. While a
//! video plays, a small mpv script notes the position in a temporary file
//! every few seconds; it goes into the history when mpv closes, or when
//! CrabTube itself is closed first.

use crate::media::{Source, Video};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How many videos to remember.
const MAX: usize = 500;
/// Less than this isn't worth resuming, seconds.
const BARELY: f64 = 30.0;
/// Start this much before where it stopped, to pick up the thread.
const REWIND: f64 = 2.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub duration: String,
    pub thumbnail: String,
    /// Seconds in, and in all (0 if unknown).
    pub position: f64,
    pub length: f64,
    /// Watched to the end at some point.
    pub finished: bool,
    /// When it was last watched, in seconds since 1970.
    pub at: u64,
}

impl Entry {
    fn new(v: &Video) -> Self {
        Entry {
            id: v.id.clone(),
            title: v.title.clone(),
            author: v.author.clone(),
            duration: v.duration.clone(),
            thumbnail: v.thumbnail.clone(),
            ..Default::default()
        }
    }

    pub fn video(&self) -> Video {
        Video {
            source: Source::YouTube,
            url: format!("https://www.youtube.com/watch?v={}", self.id),
            id: self.id.clone(),
            title: self.title.clone(),
            author: self.author.clone(),
            duration: self.duration.clone(),
            thumbnail: self.thumbnail.clone(),
            ..Default::default()
        }
    }

    /// Where to resume, unless it had barely begun or was all but over.
    pub fn resume(&self) -> Option<f64> {
        (self.position >= BARELY && !near_end(self.position, self.length)).then_some(self.position - REWIND)
    }

    /// "watched", "up to 12:34", or nothing.
    pub fn state(&self) -> String {
        match self.resume() {
            Some(_) => format!("up to {}", clock(self.position)),
            None if self.finished => "watched".into(),
            None => String::new(),
        }
    }

    /// How long ago it was watched: "5m", "3h", "2d".
    pub fn ago(&self) -> String {
        let minutes = now().saturating_sub(self.at) / 60;
        match minutes {
            0..60 => format!("{minutes}m"),
            60..1440 => format!("{}h", minutes / 60),
            1440..525_600 => format!("{}d", minutes / 1440),
            _ => format!("{}y", minutes / 525_600),
        }
    }
}

/// Credits and goodbyes count as the end.
fn near_end(position: f64, length: f64) -> bool {
    length > 0.0 && length - position < (length * 0.05).clamp(5.0, 120.0)
}

/// 754.3 -> "12:34".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The history file, newest first.
pub struct History {
    path: PathBuf,
    entries: RefCell<Vec<Entry>>,
}

impl History {
    /// The one that goes with this config file.
    pub fn beside(config: &Path) -> Self {
        let path = config.with_file_name("history.json");
        let entries = RefCell::new(read(&path));
        History { path, entries }
    }

    pub fn all(&self) -> Vec<Entry> {
        self.entries.borrow().clone()
    }

    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn get(&self, v: &Video) -> Option<Entry> {
        if v.source != Source::YouTube || v.live {
            return None;
        }
        self.entries.borrow().iter().find(|e| e.id == v.id).cloned()
    }

    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        self.change(|all| all.retain(|e| e.id != id))
    }

    pub fn clear(&self) -> std::io::Result<()> {
        self.change(Vec::clear)
    }

    fn change(&self, edit: impl FnOnce(&mut Vec<Entry>)) -> std::io::Result<()> {
        let result = update(&self.path, edit);
        self.reload();
        result
    }

    pub fn reload(&self) {
        self.entries.replace(read(&self.path));
    }

    /// Follows v while it plays. None for streams, which have no position.
    pub fn follow(&self, v: &Video) -> Option<Follower> {
        if v.source != Source::YouTube || v.live || v.id.is_empty() {
            return None;
        }
        let stem = std::env::temp_dir().join(format!("crabtube-pos-{}", std::process::id()));
        let (script, progress) = (stem.with_extension("lua"), stem.with_extension("txt"));
        let _ = std::fs::remove_file(&progress);
        std::fs::write(&script, lua_script(&progress)).ok()?;
        *lock() = Some(Playing {
            history: self.path.clone(),
            entry: Entry::new(v),
            progress,
            script: script.clone(),
        });
        Some(Follower {
            mpv_arg: format!("--script={}", script.display()),
        })
    }
}

/// Keep it until mpv exits: dropping it writes the history.
pub struct Follower {
    pub mpv_arg: String,
}

impl Drop for Follower {
    fn drop(&mut self) {
        finish();
    }
}

struct Playing {
    history: PathBuf,
    entry: Entry,
    progress: PathBuf,
    script: PathBuf,
}

static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Playing>> {
    PLAYING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts how far the current video got into the history. Also called when
/// CrabTube is closed while one is playing.
pub fn finish() {
    let mut playing = lock();
    let Some(p) = playing.take() else { return };
    // No position: it never started, so there is nothing to remember.
    if let Some((position, length)) = read_progress(&p.progress) {
        let _ = update(&p.history, |all| record(all, p.entry, position, length));
    }
    let _ = std::fs::remove_file(&p.progress);
    let _ = std::fs::remove_file(&p.script);
}

fn record(all: &mut Vec<Entry>, mut e: Entry, position: f64, length: f64) {
    let before = all.iter().position(|old| old.id == e.id).map(|i| all.remove(i));
    e.finished = near_end(position, length) || before.is_some_and(|b| b.finished);
    e.position = position;
    e.length = length;
    e.at = now();
    all.insert(0, e);
    all.truncate(MAX);
}

fn read_progress(path: &Path) -> Option<(f64, f64)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut n = text.split_whitespace().map(|n| n.parse::<f64>().ok());
    Some((n.next()??, n.next()??))
}

fn read(path: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&text).unwrap_or_else(|_| {
        // Not ours to throw away: keep it aside and start afresh.
        let _ = std::fs::rename(path, path.with_extension("json.bad"));
        Vec::new()
    })
}

/// Edits what is on disk now, which another CrabTube may have changed.
fn update(path: &Path, edit: impl FnOnce(&mut Vec<Entry>)) -> std::io::Result<()> {
    let mut all = read(path);
    edit(&mut all);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write then rename, so it is never left half-written.
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(&all)?)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The mpv script: "position length" in the progress file.
fn lua_script(progress: &Path) -> String {
    format!(
        r#"-- Generated by CrabTube to remember how far a video got.
local path = [==[{}]==]
local pos, len
mp.observe_property("time-pos", "number", function(_, v) pos = v or pos end)
mp.observe_property("duration", "number", function(_, v) len = v or len end)
local function save()
  if not pos then return end
  local f = io.open(path, "w")
  if not f then return end
  f:write(string.format("%.1f %.1f\n", pos, len or 0))
  f:close()
end
mp.add_periodic_timer(5, save)
mp.register_event("end-file", function(e)
  if e.reason == "eof" and len then pos = len end
  save()
end)
mp.register_event("shutdown", save)
"#,
        progress.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(position: f64, length: f64) -> Entry {
        let mut all = Vec::new();
        record(&mut all, Entry::default(), position, length);
        all.remove(0)
    }

    #[test]
    fn knows_what_is_worth_resuming() {
        for (position, length, state, resume) in [
            (12.0, 600.0, "", None),
            (300.0, 600.0, "up to 5:00", Some(298.0)),
            (590.0, 600.0, "watched", None),
            (600.0, 600.0, "watched", None),
            (7000.0, 7200.0, "up to 1:56:40", Some(6998.0)),
            (7100.0, 7200.0, "watched", None),
            (50.0, 0.0, "up to 0:50", Some(48.0)), // length unknown
            (40.0, 42.0, "watched", None),
        ] {
            let e = entry(position, length);
            assert_eq!(
                (e.state().as_str(), e.resume()),
                (state, resume),
                "{position}/{length}"
            );
        }
    }

    #[test]
    fn records_newest_first_without_repeats() {
        let named = |id: &str| Entry {
            id: id.into(),
            ..Default::default()
        };
        let mut all = Vec::new();
        record(&mut all, named("a"), 600.0, 600.0);
        record(&mut all, named("b"), 60.0, 600.0);
        record(&mut all, named("a"), 100.0, 600.0);
        assert_eq!(all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // Watched before, and part-way through again.
        assert!(all[0].finished);
        assert_eq!(all[0].state(), "up to 1:40");
        for i in 0..MAX + 5 {
            record(&mut all, named(&i.to_string()), 1.0, 2.0);
        }
        assert_eq!(all.len(), MAX);
    }

    #[test]
    fn keeps_a_file_and_survives_a_broken_one() {
        let dir = std::env::temp_dir().join(format!("crabtube-history-{}", std::process::id()));
        let config = dir.join("crabtube.toml");
        let h = History::beside(&config);
        assert_eq!(h.len(), 0);
        let v = Video {
            id: "x".into(),
            title: "T\u{e9}st \"quoted\"".into(),
            ..Default::default()
        };
        h.change(|all| {
            record(all, Entry::new(&v), 100.0, 600.0);
            record(all, Entry::default(), 100.0, 600.0);
        })
        .unwrap();
        let again = History::beside(&config);
        assert_eq!(again.get(&v).unwrap().title, v.title);
        assert_eq!(
            again.get(&v).unwrap().video().url,
            "https://www.youtube.com/watch?v=x"
        );
        assert!(
            again
                .get(&Video {
                    live: true,
                    ..v.clone()
                })
                .is_none()
        );
        again.remove("x").unwrap();
        assert_eq!(again.len(), 1);
        again.clear().unwrap();
        assert_eq!(again.len(), 0);

        std::fs::write(dir.join("history.json"), "{oops").unwrap();
        assert_eq!(History::beside(&config).len(), 0);
        assert!(dir.join("history.json.bad").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_progress() {
        let p = std::env::temp_dir().join(format!("crabtube-progress-{}", std::process::id()));
        std::fs::write(&p, "12.5 600.0\n").unwrap();
        assert_eq!(read_progress(&p), Some((12.5, 600.0)));
        std::fs::write(&p, "12.5").unwrap();
        assert_eq!(read_progress(&p), None);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(read_progress(&p), None);
    }

    #[test]
    fn says_how_long_ago() {
        for (seconds, said) in [
            (30, "0m"),
            (3600 * 5, "5h"),
            (86400 * 9, "9d"),
            (86400 * 800, "2y"),
        ] {
            let e = Entry {
                at: now() - seconds,
                ..Default::default()
            };
            assert_eq!(e.ago(), said);
        }
    }
}
