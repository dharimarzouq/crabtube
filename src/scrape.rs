//! Scrapes YouTube's search page: no API key needed.

use crate::error::Result;
use serde_json::Value;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const THUMB_WORKERS: usize = 8;
const THUMB_MAX_BYTES: u64 = 512 * 1024;

/// A YouTube video and its metadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub author: String,
    pub duration: String,
    pub views: String,
    pub url: String,
    pub thumbnail: String,
    /// Local copy of the thumbnail, for the preview.
    pub thumbnail_path: Option<PathBuf>,
    /// Relative publish date, e.g. "3 years ago".
    pub published: String,
}

fn agent() -> ureq::Agent {
    agent_with_timeout(Duration::from_secs(10))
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

fn fetch_page(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let mut resp = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept-Language", "en-US,en;q=0.9")
        // Skips the EU cookie-consent interstitial.
        .header("Cookie", "CONSENT=YES+1; SOCS=CAI")
        .call()?;
    Ok(resp
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_vec()?)
}

fn search_url(query: &str, sp: &str) -> String {
    format!(
        "https://www.youtube.com/results?search_query={}&sp={sp}&hl=en&gl=US",
        url_encode(query)
    )
}

/// Searches YouTube for up to `limit` videos and caches their thumbnails.
/// `progress(current, total)` is called as work completes.
pub fn search_youtube(
    query: &str,
    limit: usize,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Vec<Video>> {
    let total = 2 + limit;
    progress(0, total);
    let agent = agent();

    // sp=EgIQAQ== filters the results to videos only.
    let body = fetch_page(&agent, &search_url(query, "EgIQAQ%253D%253D"))?;
    progress(1, total);
    let mut videos = extract_videos(&body, limit)?;
    progress(2, total);

    // Not enough? A second, differently-encoded request often turns up more.
    if videos.len() < limit
        && let Ok(body) = fetch_page(&agent, &search_url(query, "EgIQAQ%25253D%25253D"))
        && let Ok(more) = extract_videos(&body, limit)
    {
        let mut seen: HashSet<String> = videos.iter().map(|v| v.id.clone()).collect();
        for v in more {
            if videos.len() >= limit {
                break;
            }
            if seen.insert(v.id.clone()) {
                videos.push(v);
            }
        }
    }
    videos.truncate(limit);

    cache_thumbnails(&agent, &mut videos, &|done| progress(2 + done, total));
    Ok(videos)
}

/// Downloads every thumbnail on a small pool of threads.
fn cache_thumbnails(agent: &ureq::Agent, videos: &mut [Video], progress: &(dyn Fn(usize) + Sync)) {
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
                        .find_map(|url| cache_thumbnail(agent, &dir, url));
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

/// The scraped thumbnail first, then the standard sizes as fallbacks.
fn thumbnail_candidates(v: &Video) -> Vec<String> {
    let mut urls = Vec::new();
    if !v.thumbnail.is_empty() {
        urls.push(v.thumbnail.clone());
    }
    if !v.id.is_empty() {
        for size in ["hqdefault", "mqdefault", "sddefault", "maxresdefault"] {
            urls.push(format!("https://i.ytimg.com/vi/{}/{size}.jpg", v.id));
        }
    }
    urls
}

/// Downloads url into dir unless already there; returns the local path.
fn cache_thumbnail(agent: &ureq::Agent, dir: &Path, url: &str) -> Option<PathBuf> {
    let path = dir.join(format!("{:016x}.jpg", fnv1a(url.as_bytes())));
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
            .header("Referer", "https://www.youtube.com/")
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

/// Pulls the ytInitialData JSON out of the page and collects video entries
/// in page order.
pub fn extract_videos(page: &[u8], limit: usize) -> Result<Vec<Video>> {
    let data = initial_data(page).ok_or("ytInitialData not found")?;
    let mut videos = Vec::new();
    let mut seen = HashSet::new();
    walk(&data, limit, &mut videos, &mut seen);
    if videos.is_empty() {
        return Err("no videos found".into());
    }
    Ok(videos)
}

fn initial_data(page: &[u8]) -> Option<Value> {
    for marker in [&b"var ytInitialData = "[..], b"window[\"ytInitialData\"] = "] {
        if let Some(i) = find(page, marker) {
            // Parse exactly one JSON value and ignore what follows it.
            let mut stream =
                serde_json::Deserializer::from_slice(&page[i + marker.len()..]).into_iter::<Value>();
            if let Some(Ok(v)) = stream.next() {
                return Some(v);
            }
        }
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Depth-first walk; returns true once the limit is reached.
fn walk(node: &Value, limit: usize, out: &mut Vec<Video>, seen: &mut HashSet<String>) -> bool {
    if out.len() >= limit {
        return true;
    }
    match node {
        Value::Object(m) => {
            for key in ["videoRenderer", "compactVideoRenderer"] {
                if let Some(v) = m.get(key).and_then(parse_video_renderer)
                    && seen.insert(v.id.clone())
                {
                    out.push(v);
                    if out.len() >= limit {
                        return true;
                    }
                }
            }
            m.values().any(|v| walk(v, limit, out, seen))
        }
        Value::Array(a) => a.iter().any(|v| walk(v, limit, out, seen)),
        _ => false,
    }
}

fn s<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    path.iter()
        .try_fold(v, |cur, k| cur.get(k))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Text from either {"simpleText": ..} or {"runs": [{"text": ..}, ..]}.
fn text(v: &Value, key: &str) -> String {
    let Some(t) = v.get(key) else { return String::new() };
    if let Some(st) = t.get("simpleText").and_then(Value::as_str) {
        return st.to_string();
    }
    t.get("runs")
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default()
}

fn first_non_empty(vals: impl IntoIterator<Item = String>) -> String {
    vals.into_iter().find(|s| !s.is_empty()).unwrap_or_default()
}

fn parse_video_renderer(vr: &Value) -> Option<Video> {
    let id = s(vr, &["videoId"]).to_string();
    let title = text(vr, "title");
    if id.is_empty() || title.is_empty() {
        return None;
    }

    // Prefer a high-quality thumbnail, else the last (largest) one listed.
    let mut thumbnail = String::new();
    if let Some(list) = vr.pointer("/thumbnail/thumbnails").and_then(Value::as_array) {
        for t in list.iter().rev() {
            let u = s(t, &["url"]);
            if u.contains("maxres") || u.contains("hq") {
                thumbnail = u.to_string();
                break;
            } else if thumbnail.is_empty() {
                thumbnail = u.to_string();
            }
        }
    }
    if thumbnail.is_empty() {
        thumbnail = s(vr, &["thumbnailInfo", "url"]).to_string();
    }
    if thumbnail.starts_with("//") {
        thumbnail.insert_str(0, "https:");
    }

    Some(Video {
        url: format!("https://www.youtube.com/watch?v={id}"),
        author: first_non_empty([text(vr, "longBylineText"), text(vr, "ownerText")]),
        duration: text(vr, "lengthText"),
        views: first_non_empty([text(vr, "viewCountText"), text(vr, "shortViewCountText")]),
        published: text(vr, "publishedTimeText"),
        id,
        title,
        thumbnail,
        thumbnail_path: None,
    })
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

    const PAGE: &str = r#"<html><script>var ytInitialData = {"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{"sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":[
        {"videoRenderer":{"videoId":"aaa","title":{"runs":[{"text":"First "},{"text":"video"}]},
          "longBylineText":{"runs":[{"text":"Chan A"}]},"lengthText":{"simpleText":"3:21"},
          "viewCountText":{"simpleText":"1,234 views"},"publishedTimeText":{"simpleText":"2 years ago"},
          "thumbnail":{"thumbnails":[{"url":"https://i.ytimg.com/vi/aaa/hqdefault.jpg?x=1"},{"url":"https://i.ytimg.com/vi/aaa/big.jpg"}]}}},
        {"adSlotRenderer":{"text":"};"}},
        {"videoRenderer":{"videoId":"aaa","title":{"runs":[{"text":"Duplicate"}]}}},
        {"videoRenderer":{"videoId":"bbb","title":{"simpleText":"Second"},"ownerText":{"runs":[{"text":"Chan B"}]}}},
        {"videoRenderer":{"videoId":"","title":{"simpleText":"No id"}}}
    ]}}]}}}}};</script></html>"#;

    #[test]
    fn extracts_videos_in_order() {
        let v = extract_videos(PAGE.as_bytes(), 10).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].title, "First video");
        assert_eq!(v[0].author, "Chan A");
        assert_eq!(v[0].duration, "3:21");
        assert_eq!(v[0].views, "1,234 views");
        assert_eq!(v[0].published, "2 years ago");
        assert_eq!(v[0].url, "https://www.youtube.com/watch?v=aaa");
        assert_eq!(v[0].thumbnail, "https://i.ytimg.com/vi/aaa/hqdefault.jpg?x=1");
        assert_eq!(v[1].title, "Second");
        assert_eq!(v[1].author, "Chan B");
    }

    #[test]
    fn respects_limit() {
        assert_eq!(extract_videos(PAGE.as_bytes(), 1).unwrap().len(), 1);
    }

    #[test]
    fn reports_missing_data() {
        assert!(extract_videos(b"<html></html>", 5).is_err());
    }

    #[test]
    fn encodes_queries() {
        assert_eq!(url_encode("rust & go/ü"), "rust+%26+go%2F%C3%BC");
    }

    #[test]
    fn thumbnail_fallbacks() {
        let v = Video {
            id: "x".into(),
            ..Default::default()
        };
        assert_eq!(
            thumbnail_candidates(&v)[0],
            "https://i.ytimg.com/vi/x/hqdefault.jpg"
        );
    }

    /// Hits the real site: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_search() {
        let v = search_youtube("rust programming", 40, &|_, _| {}).unwrap();
        for x in &v {
            println!(
                "{} | {} | {} | {} | {} | {:?}",
                x.title,
                x.author,
                x.duration,
                x.views,
                x.published,
                x.thumbnail_path
                    .as_ref()
                    .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
            );
        }
        println!("count = {}", v.len());
        assert!(v.len() >= 15);
        assert!(v.iter().filter(|x| x.thumbnail_path.is_some()).count() >= v.len() - 2);
    }
}
