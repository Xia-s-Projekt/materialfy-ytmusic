//! Lyrics parser (`next` -> `MPLYt*` -> `ANDROID_MUSIC` timed lyrics / `WEB_REMIX` plain lyrics).

use serde_json::Value;

use crate::parsers::item::run_text;

#[derive(Clone, Debug)]
pub struct TimedLyricLine {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Clone, Debug)]
pub enum ParsedLyrics {
    Timed(Vec<TimedLyricLine>),
    Plain(String),
}

/// Extract `MPLYt...` lyrics browseId from a `/next` response.
pub fn extract_lyrics_browse_id(next_resp: &Value) -> Option<String> {
    if let Some(tabs) = next_resp
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(Value::as_array)
    {
        for tab in tabs {
            if let Some(bid) = tab
                .pointer("/tabRenderer/endpoint/browseEndpoint/browseId")
                .and_then(Value::as_str)
            {
                if bid.starts_with("MPLYt") {
                    return Some(bid.to_string());
                }
            }
        }
    }
    find_mply(next_resp)
}

fn find_mply(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(bid) = map.get("browseId").and_then(Value::as_str) {
                if bid.starts_with("MPLYt") {
                    return Some(bid.to_string());
                }
            }
            for v in map.values() {
                if let Some(found) = find_mply(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_mply(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// Parse `ANDROID_MUSIC` or `WEB_REMIX` lyrics browse response.
pub fn parse_lyrics_response(resp: &Value) -> Option<ParsedLyrics> {
    let mut timed = Vec::new();
    collect_timed_lyrics(resp, &mut timed);
    if timed.iter().any(|l| l.start_ms > 0 || l.end_ms > 0) {
        return Some(ParsedLyrics::Timed(timed));
    }
    if let Some(plain) = find_plain_lyrics(resp) {
        if !plain.trim().is_empty() {
            return Some(ParsedLyrics::Plain(plain));
        }
    }
    None
}

fn collect_timed_lyrics(node: &Value, out: &mut Vec<TimedLyricLine>) {
    match node {
        Value::Object(map) => {
            if let (Some(text), Some(cue)) = (
                map.get("lyricLine").and_then(Value::as_str),
                map.get("cueRange").and_then(Value::as_object),
            ) {
                let start_ms = cue
                    .get("startTimeMilliseconds")
                    .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse::<i64>().ok()))
                    .unwrap_or(0);
                let end_ms = cue
                    .get("endTimeMilliseconds")
                    .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse::<i64>().ok()))
                    .unwrap_or(0);
                out.push(TimedLyricLine {
                    text: text.to_string(),
                    start_ms,
                    end_ms,
                });
                return;
            }
            for v in map.values() {
                collect_timed_lyrics(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_timed_lyrics(v, out);
            }
        }
        _ => {}
    }
}

fn find_plain_lyrics(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                if let Some(desc) = shelf.get("description") {
                    let text = run_text(desc);
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
            for v in map.values() {
                if let Some(found) = find_plain_lyrics(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_plain_lyrics(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}
