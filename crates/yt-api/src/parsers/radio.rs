//! Watch-next / Radio queue parser (`next` -> `playlistPanelRenderer`).

use serde_json::Value;

use md3_model::TrackItem;

use crate::artwork::pick_best_thumbnail;
use crate::map::{COVER_LARGE_PX, COVER_PX};
use crate::parsers::item::{extract_metadata, has_explicit_badge, run_text};
use crate::util::duration_ms;

#[derive(Clone, Debug, Default)]
pub struct RadioQueuePage {
    pub tracks: Vec<TrackItem>,
    pub continuation: Option<String>,
}

pub fn parse_next_queue(resp: &Value) -> RadioQueuePage {
    let panel = resp
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer")
        .or_else(|| resp.pointer("/continuationContents/playlistPanelContinuation"))
        .unwrap_or(&Value::Null);

    let mut tracks = Vec::new();
    if let Some(contents) = panel.get("contents").and_then(Value::as_array) {
        for item in contents {
            let Some(r) = item
                .get("playlistPanelVideoRenderer")
                .or_else(|| item.pointer("/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer"))
            else {
                continue;
            };
            let video_id = r.get("videoId").and_then(Value::as_str).unwrap_or("");
            let title = r.get("title").map(run_text).unwrap_or_default();
            if video_id.is_empty() || title.is_empty() {
                continue;
            }
            let byline = r
                .pointer("/longBylineText/runs")
                .or_else(|| r.pointer("/shortBylineText/runs"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let meta = extract_metadata(&byline);
            let artists = meta
                .artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let dur = r
                .get("lengthText")
                .map(|v| duration_ms(&run_text(v)))
                .unwrap_or(0);
            let thumbs = r
                .pointer("/thumbnail/thumbnails")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let cover = pick_best_thumbnail(&thumbs, COVER_PX);
            let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);
            let set_video_id = r
                .get("playlistSetVideoId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            tracks.push(TrackItem {
                track_id: video_id.to_string(),
                album_id: meta.album_id,
                title,
                artists,
                artist_refs: meta.artists,
                album: meta.album_name,
                cover,
                cover_large,
                duration_ms: dur,
                explicit: has_explicit_badge(r),
                available: true,
                uri: format!("ytmusic:track:{video_id}"),
                set_video_id,
                ..Default::default()
            });
        }
    }

    let continuation = panel
        .get("continuations")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter().find_map(|c| {
                c.pointer("/nextRadioContinuationData/continuation")
                    .or_else(|| c.pointer("/nextContinuationData/continuation"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
        });

    RadioQueuePage {
        tracks,
        continuation,
    }
}
