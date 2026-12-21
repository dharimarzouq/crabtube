//! Scrapes YouTube's search page: no API key needed.

use crate::error::Result;
use crate::media::{Source, USER_AGENT, Video, agent, cache_thumbnails, url_encode};
use serde_json::Value;
use std::collections::HashSet;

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

    let views = first_non_empty([text(vr, "viewCountText"), text(vr, "shortViewCountText")]);
    let mut duration = text(vr, "lengthText");
    // A live stream has no length, and a count of people "watching" now.
    let live = duration.is_empty() && views.contains("watching");
    if live {
        duration = "LIVE".into();
    }

    Some(Video {
        source: Source::YouTube,
        url: format!("https://www.youtube.com/watch?v={id}"),
        author: first_non_empty([text(vr, "longBylineText"), text(vr, "ownerText")]),
        duration,
        views,
        published: text(vr, "publishedTimeText"),
        id,
        title,
        thumbnail,
        thumbnail_path: None,
        live,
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
    fn marks_youtube_live_streams() {
        let page = r#"var ytInitialData = {"x":[{"videoRenderer":{"videoId":"live1","title":{"simpleText":"Radio"},
            "viewCountText":{"runs":[{"text":"1,234"},{"text":" watching"}]}}},
            {"videoRenderer":{"videoId":"vod1","title":{"simpleText":"Clip"},"lengthText":{"simpleText":"1:00"},
            "viewCountText":{"simpleText":"5 views"}}}]};"#;
        let v = extract_videos(page.as_bytes(), 10).unwrap();
        assert!(v[0].live);
        assert_eq!(v[0].duration, "LIVE");
        assert_eq!(v[0].views, "1,234 watching");
        assert!(!v[1].live);
        assert_eq!(v[1].duration, "1:00");
    }

    #[test]
    fn respects_limit() {
        assert_eq!(extract_videos(PAGE.as_bytes(), 1).unwrap().len(), 1);
    }

    #[test]
    fn reports_missing_data() {
        assert!(extract_videos(b"<html></html>", 5).is_err());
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
