//! What every source (YouTube, Twitch) shares: the `Video` type, the
//! HTTP client and the thumbnail cache.

use crate::error::Result;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                              (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const THUMB_WORKERS: usize = 8;
const THUMB_MAX_BYTES: u64 = 512 * 1024;
/// Live previews change constantly, so a cached one is reused for this long.
const LIVE_THUMB_TTL_SECS: u64 = 300;

/// Where a video or stream comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    YouTube,
    Twitch,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::YouTube => "YouTube",
            Source::Twitch => "Twitch",
        }
    }

    /// Sent with thumbnail requests, as a browser on that site would.
    fn referer(self) -> &'static str {
        match self {
            Source::YouTube => "https://www.youtube.com/",
            Source::Twitch => "https://www.twitch.tv/",
        }
    }

    /// Searches this source for up to `limit` results and caches their
    /// thumbnails. `progress(current, total)` is called as work completes.
    pub fn search(
        self,
        query: &str,
        limit: usize,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<Vec<Video>> {
        match self {
            Source::YouTube => crate::scrape::search_youtube(query, limit, progress),
            Source::Twitch => crate::twitch::search(query, limit, progress),
        }
    }
}

/// A video or live stream and its metadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Video {
    pub source: Source,
    /// YouTube video ID, or the channel's login on Twitch.
    pub id: String,
    pub title: String,
    pub author: String,
    /// "3:21", or "LIVE" for streams.
    pub duration: String,
    pub views: String,
    pub url: String,
    pub thumbnail: String,
    /// Local copy of the thumbnail, for the preview.
    pub thumbnail_path: Option<PathBuf>,
    /// Relative publish date ("3 years ago"), or the game or category for streams.
    pub published: String,
    /// Broadcasting right now.
    pub live: bool,
}

/// An HTTP client using the system's trusted certificates.
pub fn agent_with_timeout(timeout: Duration) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

pub fn agent() -> ureq::Agent {
    agent_with_timeout(Duration::from_secs(10))
}

/// 1234567 -> "1,234,567".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Downloads every thumbnail on a small pool of threads.
pub fn cache_thumbnails(agent: &ureq::Agent, videos: &mut [Video], progress: &(dyn Fn(usize) + Sync)) {
    let dir = std::env::temp_dir().join("crabtube-thumbs");
    let _ = std::fs::create_dir_all(&dir);
    let next = AtomicUsize::new(0);
    let done = Mutex::new(0usize);
    let paths: Vec<Mutex<Option<PathBuf>>> = videos.iter().map(|_| Mutex::new(None)).collect();
    let videos_ro: &[Video] = videos;

    std::thread::scope(|s| {
        for _ in 0..THUMB_WORKERS.min(videos_ro.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(v) = videos_ro.get(i) else { break };
                    let path = thumbnail_candidates(v)
                        .iter()
                        .find_map(|url| cache_thumbnail(agent, &dir, url, v.live, v.source.referer()));
                    *paths[i].lock().unwrap() = path;
                    let mut d = done.lock().unwrap();
                    *d += 1;
                    progress(*d);
                }
            });
        }
    });

    for (v, p) in videos.iter_mut().zip(paths) {
        v.thumbnail_path = p.into_inner().unwrap();
    }
}

/// The scraped thumbnail first, then (YouTube only) the standard sizes as
/// fallbacks.
fn thumbnail_candidates(v: &Video) -> Vec<String> {
    let mut urls = Vec::new();
    if !v.thumbnail.is_empty() {
        urls.push(v.thumbnail.clone());
    }
    if v.source == Source::YouTube && !v.id.is_empty() {
        for size in ["hqdefault", "mqdefault", "sddefault", "maxresdefault"] {
            urls.push(format!("https://i.ytimg.com/vi/{}/{size}.jpg", v.id));
        }
    }
    urls
}

/// The cache file name for a thumbnail. A live stream's preview URL stays the
/// same while its picture changes, so live ones are renamed every few minutes.
fn cache_name(url: &str, live: bool, now_secs: u64) -> String {
    let key = if live {
        format!("{url}#{}", now_secs / LIVE_THUMB_TTL_SECS)
    } else {
        url.to_string()
    };
    format!("{:016x}.jpg", fnv1a(key.as_bytes()))
}

/// Downloads url into dir unless already there; returns the local path.
fn cache_thumbnail(agent: &ureq::Agent, dir: &Path, url: &str, live: bool, referer: &str) -> Option<PathBuf> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(cache_name(url, live, now));
    if path.exists() {
        return Some(path);
    }
    for attempt in 0..3u64 {
        let resp = agent
            .get(url)
            .config()
            .timeout_global(Some(Duration::from_secs(2 + attempt)))
            .build()
            .header("User-Agent", USER_AGENT)
            .header("Accept", "image/webp,image/apng,image/*,*/*;q=0.8")
            .header("Referer", referer)
            .call();
        let Ok(mut resp) = resp else { continue };
        let mut data = Vec::new();
        if resp
            .body_mut()
            .as_reader()
            .take(THUMB_MAX_BYTES)
            .read_to_end(&mut data)
            .is_err()
            || data.is_empty()
            || is_html(&data)
        {
            continue;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            return Some(path);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    None
}

fn is_html(data: &[u8]) -> bool {
    data.starts_with(b"<!DOCTYPE html") || data.starts_with(b"<html")
}

/// Percent-encodes a query string value (spaces become '+').
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 64-bit FNV-1a: a stable name for cached thumbnails.
fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(url_encode("rust & go/ü"), "rust+%26+go%2F%C3%BC");
    }

    #[test]
    fn groups_thousands() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(64802), "64,802");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn youtube_gets_fallback_thumbnails_others_do_not() {
        let yt = Video {
            id: "x".into(),
            ..Default::default()
        };
        assert_eq!(
            thumbnail_candidates(&yt)[0],
            "https://i.ytimg.com/vi/x/hqdefault.jpg"
        );
        let tw = Video {
            source: Source::Twitch,
            id: "x".into(),
            thumbnail: "https://t/x.jpg".into(),
            ..Default::default()
        };
        assert_eq!(thumbnail_candidates(&tw), vec!["https://t/x.jpg"]);
    }

    #[test]
    fn live_thumbnails_expire_but_vod_ones_do_not() {
        let u = "https://t/x.jpg";
        assert_eq!(
            cache_name(u, true, 1000),
            cache_name(u, true, 1000 + 299 - 1000 % 300)
        );
        assert_ne!(cache_name(u, true, 0), cache_name(u, true, 300));
        assert_eq!(cache_name(u, false, 0), cache_name(u, false, 99999));
    }
}
