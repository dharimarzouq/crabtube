//! Twitch search through the same GraphQL endpoint twitch.tv uses, with the
//! public web client ID. No login or API key is needed.
//!
//! Only live streams are listed: `searchStreams` matches titles, games and
//! channel names, and `searchUsers` adds channels whose name looks like the
//! query (those first, so typing a streamer's name puts them on top).

use crate::error::Result;
use crate::media::{Source, Video, agent, cache_thumbnails, thousands};
use serde_json::{Value, json};
use std::collections::HashSet;

const GQL: &str = "https://gql.twitch.tv/gql";
/// The client ID twitch.tv's own web player uses.
const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
/// The most `searchStreams` returns in one request.
const MAX_PER_REQUEST: usize = 100;

const STREAM_FIELDS: &str = "title viewersCount game{displayName} previewImageURL(width:320,height:180)";

fn query() -> String {
    format!(
        "query($q:String!,$n:Int!){{\
         searchUsers(userQuery:$q,first:5){{edges{{node{{login displayName stream{{{STREAM_FIELDS}}}}}}}}}\
         searchStreams(userQuery:$q,first:$n){{edges{{node{{broadcaster{{login displayName}} {STREAM_FIELDS}}}}}}}\
         }}"
    )
}

/// Searches live Twitch streams.
pub fn search(q: &str, limit: usize, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Vec<Video>> {
    let total = 2 + limit;
    progress(0, total);
    let agent = agent();
    let body = json!({
        "query": query(),
        "variables": { "q": q, "n": limit.clamp(1, MAX_PER_REQUEST) },
    });
    let mut resp = agent
        .post(GQL)
        .header("Client-ID", CLIENT_ID)
        .header("Content-Type", "application/json")
        .send(body.to_string())?;
    let bytes = resp.body_mut().read_to_vec()?;
    progress(1, total);

    let reply: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("Twitch sent an unreadable reply: {e}"))?;
    let mut videos = parse(&reply, limit);
    if videos.is_empty() {
        return Err(match failure(&reply) {
            Some(msg) => msg.into(),
            None => "no live streams found".into(),
        });
    }
    progress(2, total);

    cache_thumbnails(&agent, &mut videos, &|done| progress(2 + done, total));
    Ok(videos)
}

/// A readable reason when Twitch refused the query.
fn failure(reply: &Value) -> Option<String> {
    let err = reply["errors"].as_array()?.first()?;
    if err["extensions"]["code"] == "IntegrityCheckFailed" {
        return Some("Twitch is asking for a bot check right now; try again in a little while".into());
    }
    Some(format!(
        "Twitch: {}",
        err["message"].as_str().unwrap_or("request failed")
    ))
}

fn parse(reply: &Value, limit: usize) -> Vec<Video> {
    let users = reply["data"]["searchUsers"]["edges"].as_array();
    let streams = reply["data"]["searchStreams"]["edges"].as_array();

    // Channels that are live right now, then the stream results.
    let from_users = users.into_iter().flatten().filter_map(|e| {
        let n = &e["node"];
        stream_video(n["login"].as_str()?, n["displayName"].as_str(), &n["stream"])
    });
    let from_streams = streams.into_iter().flatten().filter_map(|e| {
        let n = &e["node"];
        let b = &n["broadcaster"];
        stream_video(b["login"].as_str()?, b["displayName"].as_str(), n)
    });

    let mut seen = HashSet::new();
    from_users
        .chain(from_streams)
        .filter(|v| seen.insert(v.id.clone()))
        .take(limit)
        .collect()
}

/// A live stream, or None if the channel is offline (`stream` is null).
fn stream_video(login: &str, display_name: Option<&str>, stream: &Value) -> Option<Video> {
    if stream.is_null() {
        return None;
    }
    let viewers = stream["viewersCount"].as_u64().unwrap_or(0);
    Some(Video {
        source: Source::Twitch,
        id: login.to_string(),
        title: stream["title"].as_str().unwrap_or("").trim().to_string(),
        author: display_name.unwrap_or(login).to_string(),
        duration: "LIVE".into(),
        views: format!("{} watching", thousands(viewers)),
        url: format!("https://www.twitch.tv/{login}"),
        thumbnail: stream["previewImageURL"].as_str().unwrap_or("").to_string(),
        published: stream["game"]["displayName"].as_str().unwrap_or("").to_string(),
        live: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> Value {
        json!({"data": {
            "searchUsers": {"edges": [
                {"node": {"login": "shroud", "displayName": "shroud", "stream": null}},
                {"node": {"login": "caseoh_", "displayName": "caseoh_", "stream": {
                    "title": "SPOOKY TIME", "viewersCount": 64802,
                    "game": {"displayName": "Games + Demos"},
                    "previewImageURL": "https://static-cdn.jtvnw.net/previews-ttv/live_user_caseoh_-320x180.jpg"}}}
            ]},
            "searchStreams": {"edges": [
                {"node": {"broadcaster": {"login": "traves", "displayName": "Traves"}, "title": " christmas ",
                          "viewersCount": 108, "game": null, "previewImageURL": null}},
                {"node": {"broadcaster": {"login": "caseoh_", "displayName": "caseoh_"}, "title": "dupe",
                          "viewersCount": 1, "game": {"displayName": "x"}, "previewImageURL": ""}}
            ]}
        }})
    }

    #[test]
    fn live_channels_first_then_streams_without_duplicates() {
        let v = parse(&reply(), 10);
        let ids: Vec<&str> = v.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["caseoh_", "traves"]); // offline "shroud" and the duplicate are dropped
        assert_eq!(v[0].title, "SPOOKY TIME");
        assert_eq!(v[0].views, "64,802 watching");
        assert_eq!(v[0].duration, "LIVE");
        assert_eq!(v[0].published, "Games + Demos");
        assert_eq!(v[0].url, "https://www.twitch.tv/caseoh_");
        assert!(v[0].live && v[0].source == Source::Twitch);
        assert_eq!(v[1].title, "christmas");
        assert_eq!(v[1].author, "Traves");
        assert_eq!(v[1].published, "");
    }

    #[test]
    fn respects_limit() {
        assert_eq!(parse(&reply(), 1).len(), 1);
    }

    #[test]
    fn explains_the_integrity_check() {
        let r = json!({"errors": [{"message": "failed integrity check", "extensions": {"code": "IntegrityCheckFailed"}}],
                       "data": {"searchStreams": null}});
        assert!(parse(&r, 5).is_empty());
        assert!(failure(&r).unwrap().contains("bot check"));
        assert_eq!(failure(&json!({"data": {}})), None);
    }

    /// Hits the real service: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_search() {
        let v = search("minecraft", 30, &|_, _| {}).unwrap();
        for x in &v {
            println!(
                "{} | {} | {} | {} | {}",
                x.author,
                x.title,
                x.views,
                x.published,
                x.thumbnail_path.is_some()
            );
        }
        assert!(v.len() >= 10);
        assert!(v.iter().filter(|x| x.thumbnail_path.is_some()).count() >= v.len() - 3);
    }
}
