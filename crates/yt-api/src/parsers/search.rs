//! Search InnerTube parser (`search` & `music/get_search_suggestions`).

use serde_json::Value;

use md3_model::{
    AlbumItem, ArtistItem, EpisodeItem, PlaylistItem, SearchBest, SearchTotals, ShowItem, TrackItem,
};

use crate::artwork::pick_best_thumbnail;
use crate::map::{COVER_LARGE_PX, COVER_PX};
use crate::parsers::item::{
    ParsedItem, browse_id_of, extract_metadata, page_type_of, parse_responsive_list_item,
    parse_two_row_item, run_text, watch_endpoint_of,
};

pub fn filter_params(filter: Option<&str>) -> Option<&'static str> {
    match filter? {
        "songs" => Some("EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D"),
        "videos" => Some("EgWKAQIQAWoKEAkQChAFEAMQBA%3D%3D"),
        "albums" => Some("EgWKAQIYAWoKEAkQChAFEAMQBA%3D%3D"),
        "artists" => Some("EgWKAQIgAWoKEAkQChAFEAMQBA%3D%3D"),
        "playlists" => Some("EgeKAQQoAEABagoQAxAEEAoQCRAF"),
        "featured_playlists" => Some("EgeKAQQoADgBagwQDhAKEAMQBRAJEAQ%3D"),
        "podcasts" => Some("EgWKAQJQAWoKEAkQChAFEAMQBA%3D%3D"),
        "episodes" => Some("EgWKAQJIAWoKEAkQChAFEAMQBA%3D%3D"),
        _ => None,
    }
}

#[derive(Default)]
pub struct ParsedSearch {
    pub tracks: Vec<TrackItem>,
    pub albums: Vec<AlbumItem>,
    pub artists: Vec<ArtistItem>,
    pub playlists: Vec<PlaylistItem>,
    pub shows: Vec<ShowItem>,
    pub episodes: Vec<EpisodeItem>,
    pub totals: SearchTotals,
    pub best: Option<SearchBest>,
}

fn push_item(out: &mut ParsedSearch, item: ParsedItem) {
    match item {
        ParsedItem::Track(t, _, _) => out.tracks.push(t),
        ParsedItem::Album(a) => out.albums.push(a),
        ParsedItem::Artist(a, _) => out.artists.push(a),
        ParsedItem::Playlist(p, _) => out.playlists.push(p),
        ParsedItem::Show(s) => out.shows.push(s),
        ParsedItem::Episode(e) => out.episodes.push(e),
    }
}

fn parse_top_result(card: &Value) -> Option<(String, serde_json::Map<String, Value>)> {
    let title = card.get("title").map(run_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let nav = card
        .get("onTap")
        .or_else(|| card.pointer("/title/runs/0/navigationEndpoint"))
        .unwrap_or(&Value::Null);
    let sub_runs = card
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let meta = extract_metadata(&sub_runs);
    let thumbs = card
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cover = pick_best_thumbnail(&thumbs, COVER_PX);
    let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);

    let vid = watch_endpoint_of(nav)
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !vid.is_empty() {
        let artists = meta
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let t = TrackItem {
            track_id: vid.to_string(),
            album_id: meta.album_id,
            title,
            artists,
            artist_refs: meta.artists,
            album: meta.album_name,
            cover,
            cover_large,
            duration_ms: meta.duration_ms,
            available: true,
            uri: format!("ytmusic:track:{vid}"),
            play_count: meta.play_count,
            ..Default::default()
        };
        let obj = serde_json::to_value(&t).ok()?.as_object()?.clone();
        return Some(("track".to_string(), obj));
    }

    let bid = browse_id_of(nav);
    let pt = page_type_of(nav);
    if bid.starts_with("UC") || pt.contains("ARTIST") {
        let a = ArtistItem {
            artist_id: bid.to_string(),
            uri: format!("ytmusic:artist:{bid}"),
            name: title,
            cover,
            cover_large,
            followers: meta.play_count,
            ..Default::default()
        };
        let obj = serde_json::to_value(&a).ok()?.as_object()?.clone();
        return Some(("artist".to_string(), obj));
    }
    if bid.starts_with("MPREb_") || pt.contains("ALBUM") {
        let artists = meta
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let a = AlbumItem {
            album_id: bid.to_string(),
            uri: format!("ytmusic:album:{bid}"),
            title,
            artists,
            artist_refs: meta.artists,
            year: meta.year,
            kind: if meta.item_type.is_empty() {
                "Album".to_string()
            } else {
                meta.item_type
            },
            cover,
            cover_large,
            ..Default::default()
        };
        let obj = serde_json::to_value(&a).ok()?.as_object()?.clone();
        return Some(("album".to_string(), obj));
    }
    if !bid.is_empty() {
        let clean = bid.strip_prefix("VL").unwrap_or(bid);
        let p = PlaylistItem {
            playlist_id: clean.to_string(),
            uri: format!("ytmusic:playlist:{clean}"),
            title,
            cover,
            owner: meta.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
            ..Default::default()
        };
        let obj = serde_json::to_value(&p).ok()?.as_object()?.clone();
        return Some(("playlist".to_string(), obj));
    }
    None
}

fn parse_section(out: &mut ParsedSearch, sec: &Value) {
    if let Some(card) = sec.get("musicCardShelfRenderer") {
        if out.best.is_none() {
            if let Some((kind, item)) = parse_top_result(card) {
                out.best = Some(SearchBest { kind, item });
            }
        }
        if let Some(contents) = card.get("contents").and_then(Value::as_array) {
            for c in contents {
                if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                    if let Some(item) = parse_responsive_list_item(r) {
                        push_item(out, item);
                    }
                }
            }
        }
    } else if let Some(shelf) = sec.get("musicShelfRenderer") {
        if let Some(contents) = shelf.get("contents").and_then(Value::as_array) {
            for c in contents {
                if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                    if let Some(item) = parse_responsive_list_item(r) {
                        push_item(out, item);
                    }
                } else if let Some(r) = c.get("musicTwoRowItemRenderer") {
                    if let Some(item) = parse_two_row_item(r) {
                        push_item(out, item);
                    }
                }
            }
        }
    } else if let Some(item_sec) = sec.get("itemSectionRenderer") {
        if let Some(contents) = item_sec.get("contents").and_then(Value::as_array) {
            for c in contents {
                if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                    if let Some(item) = parse_responsive_list_item(r) {
                        push_item(out, item);
                    }
                } else if let Some(r) = c.get("musicTwoRowItemRenderer") {
                    if let Some(item) = parse_two_row_item(r) {
                        push_item(out, item);
                    }
                } else {
                    parse_section(out, c);
                }
            }
        }
    } else if let Some(carousel) = sec.get("musicCarouselShelfRenderer") {
        if let Some(contents) = carousel.get("contents").and_then(Value::as_array) {
            for c in contents {
                if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                    if let Some(item) = parse_responsive_list_item(r) {
                        push_item(out, item);
                    }
                } else if let Some(r) = c.get("musicTwoRowItemRenderer") {
                    if let Some(item) = parse_two_row_item(r) {
                        push_item(out, item);
                    }
                }
            }
        }
    }
}

pub fn parse_search_response(resp: &Value) -> ParsedSearch {
    let mut out = ParsedSearch::default();
    let sections = resp
        .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .or_else(|| resp.pointer("/contents/sectionListRenderer/contents"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for sec in &sections {
        parse_section(&mut out, sec);
    }

    out.totals = SearchTotals {
        tracks: out.tracks.len() as i64,
        albums: out.albums.len() as i64,
        artists: out.artists.len() as i64,
        playlists: out.playlists.len() as i64,
        shows: out.shows.len() as i64,
        episodes: out.episodes.len() as i64,
    };

    if out.best.is_none() {
        if let Some(first) = out.tracks.first() {
            if let Some(obj) = serde_json::to_value(first).ok().and_then(|v| v.as_object().cloned()) {
                out.best = Some(SearchBest {
                    kind: "track".into(),
                    item: obj,
                });
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_item_section_renderer_search_results() {
        let resp = json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "itemSectionRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "flexColumns": [
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": {
                                                                    "runs": [{
                                                                        "text": "Stellar Stellar",
                                                                        "navigationEndpoint": {
                                                                            "watchEndpoint": { "videoId": "a51VH9BYzZA" }
                                                                        }
                                                                    }]
                                                                }
                                                            }
                                                        },
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": {
                                                                    "runs": [
                                                                        { "text": "Song" },
                                                                        { "text": " • " },
                                                                        {
                                                                            "text": "Hoshimachi Suisei",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": { "browseId": "UC5CwaMl1eIgY8h02uZw7u8A" }
                                                                            }
                                                                        },
                                                                        { "text": " • " },
                                                                        { "text": "5:01" }
                                                                    ]
                                                                }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let parsed = parse_search_response(&resp);
        assert_eq!(parsed.tracks.len(), 1);
        assert_eq!(parsed.tracks[0].track_id, "a51VH9BYzZA");
        assert_eq!(parsed.tracks[0].title, "Stellar Stellar");
        assert_eq!(parsed.totals.tracks, 1);
        assert!(parsed.best.is_some());
    }
}
