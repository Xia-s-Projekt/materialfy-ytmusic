//! Album, Artist, Playlist, Library, Podcast & New Releases InnerTube parsers.

use serde_json::Value;

use md3_model as m;

use crate::artwork::pick_best_thumbnail;
use crate::map::{COVER_LARGE_PX, COVER_PX};
use crate::parsers::item::{
    ParsedItem, browse_id_of, parse_compact_count, parse_responsive_list_item, parse_two_row_item,
    run_text, watch_endpoint_of,
};

/// Collect all `musicResponsiveListItemRenderer` and `musicTwoRowItemRenderer` items from a browse response.
pub fn collect_browse_items(resp: &Value) -> Vec<ParsedItem> {
    let mut out = Vec::new();
    walk_items(resp, &mut out);
    out
}

fn walk_items(node: &Value, out: &mut Vec<ParsedItem>) {
    match node {
        Value::Object(map) => {
            if let Some(r) = map.get("musicResponsiveListItemRenderer") {
                if let Some(item) = parse_responsive_list_item(r) {
                    out.push(item);
                }
                return;
            }
            if let Some(r) = map.get("musicTwoRowItemRenderer") {
                if let Some(item) = parse_two_row_item(r) {
                    out.push(item);
                }
                return;
            }
            for v in map.values() {
                walk_items(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                walk_items(v, out);
            }
        }
        _ => {}
    }
}

pub fn find_continuation(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(tok) = node
                .pointer("/nextContinuationData/continuation")
                .or_else(|| node.pointer("/continuationCommand/token"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(tok.to_string());
            }
            for v in map.values() {
                if let Some(tok) = find_continuation(v) {
                    return Some(tok);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(tok) = find_continuation(v) {
                    return Some(tok);
                }
            }
            None
        }
        _ => None,
    }
}

/// Parsed Album browse response (`MPREb_*`).
pub struct ParsedAlbum {
    pub info: m::AlbumInfo,
    pub audio_playlist_id: String,
    pub tracks: Vec<m::TrackItem>,
}

pub fn parse_album_browse(album_id: &str, resp: &Value) -> ParsedAlbum {
    let header = resp
        .pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer")
        .or_else(|| resp.pointer("/header/musicDetailHeaderRenderer"))
        .or_else(|| resp.pointer("/header/musicResponsiveHeaderRenderer"))
        .unwrap_or(&Value::Null);

    let title = header.get("title").map(run_text).unwrap_or_default();
    let thumbs = header
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| header.pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cover = pick_best_thumbnail(&thumbs, COVER_PX);
    let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);

    let mut artist_refs = Vec::new();
    if let Some(runs) = header
        .pointer("/straplineTextOne/runs")
        .or_else(|| header.pointer("/subtitle/runs"))
        .and_then(Value::as_array)
    {
        for r in runs {
            let name = r.get("text").and_then(Value::as_str).unwrap_or("").trim();
            if name.is_empty() || matches!(name, "•" | "," | "&") {
                continue;
            }
            let bid = browse_id_of(r.get("navigationEndpoint").unwrap_or(&Value::Null));
            if bid.starts_with("UC") || !header.pointer("/straplineTextOne/runs").is_none() {
                if !matches!(name.to_ascii_lowercase().as_str(), "album" | "single" | "ep")
                    && !(name.len() == 4 && name.chars().all(|c| c.is_ascii_digit()))
                {
                    artist_refs.push(m::ArtistRef {
                        id: bid.to_string(),
                        name: name.to_string(),
                    });
                }
            }
        }
    }
    let artists = artist_refs
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let subtitle_str = header.get("subtitle").map(run_text).unwrap_or_default();
    let mut year = 0_i64;
    let mut kind = "Album".to_string();
    for seg in subtitle_str.split('•') {
        let seg = seg.trim();
        if seg.len() == 4 && seg.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(y) = seg.parse::<i64>() {
                year = y;
            }
        } else if matches!(seg.to_ascii_lowercase().as_str(), "album" | "single" | "ep") {
            kind = seg.to_string();
        }
    }

    // Audio playlist ID (OLAK5uy_...) from canonical URL or header buttons
    let mut audio_playlist_id = resp
        .pointer("/microformat/microformatDataRenderer/urlCanonical")
        .and_then(Value::as_str)
        .and_then(|u| u.split("list=").nth(1))
        .map(|s| s.split('&').next().unwrap_or(s).to_string())
        .unwrap_or_default();
    if audio_playlist_id.is_empty() {
        if let Some(pl) = find_playlist_id(header) {
            audio_playlist_id = pl;
        }
    }

    // Secondary contents tracks
    let secondary = resp
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents")
        .or_else(|| resp.pointer("/contents/singleColumnBrowseResultsRenderer"))
        .unwrap_or(&Value::Null);

    let mut tracks: Vec<m::TrackItem> = Vec::new();
    for item in collect_browse_items(secondary) {
        if let ParsedItem::Track(mut t, _, _) = item {
            if t.album.is_empty() {
                t.album = title.clone();
            }
            if t.album_id.is_empty() {
                t.album_id = album_id.to_string();
            }
            if t.cover.is_empty() {
                t.cover = cover.clone();
                t.cover_large = cover_large.clone();
            }
            if t.artists.is_empty() {
                t.artists = artists.clone();
                t.artist_refs = artist_refs.clone();
            }
            tracks.push(t);
        }
    }

    let duration_ms: i64 = tracks.iter().map(|t| t.duration_ms).sum();
    let item = m::AlbumItem {
        album_id: album_id.to_string(),
        uri: format!("ytmusic:album:{album_id}"),
        title,
        artists,
        artist_refs,
        year,
        kind,
        track_count: tracks.len() as i64,
        cover,
        cover_large,
        ..Default::default()
    };

    ParsedAlbum {
        info: m::AlbumInfo {
            item,
            duration_ms,
            release_date: if year > 0 { year.to_string() } else { String::new() },
            ..Default::default()
        },
        audio_playlist_id,
        tracks,
    }
}

fn find_playlist_id(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(pl) = node
                .pointer("/watchPlaylistEndpoint/playlistId")
                .or_else(|| node.pointer("/watchEndpoint/playlistId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(pl.to_string());
            }
            for v in map.values() {
                if let Some(pl) = find_playlist_id(v) {
                    return Some(pl);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(pl) = find_playlist_id(v) {
                    return Some(pl);
                }
            }
            None
        }
        _ => None,
    }
}

/// Parsed Artist browse response (`UC*`).
pub struct ParsedArtist {
    pub info: m::ArtistInfo,
    pub popular: Vec<m::TrackItem>,
    pub albums: Vec<m::AlbumItem>,
    pub similar: Vec<m::ArtistItem>,
    pub radio_playlist_id: Option<String>,
}

pub fn parse_artist_browse(channel_id: &str, resp: &Value) -> ParsedArtist {
    let header = resp
        .pointer("/header/musicImmersiveHeaderRenderer")
        .or_else(|| resp.pointer("/header/musicVisualHeaderRenderer"))
        .or_else(|| resp.pointer("/header/musicHeaderRenderer"))
        .or_else(|| resp.pointer("/header/musicDetailHeaderRenderer"))
        .unwrap_or(&Value::Null);

    let name = header.get("title").map(run_text).unwrap_or_default();
    let biography = header.get("description").map(run_text).unwrap_or_default();

    let thumbs = header
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| header.pointer("/foregroundThumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cover = pick_best_thumbnail(&thumbs, COVER_PX);
    let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);
    let header_image = pick_best_thumbnail(&thumbs, 1200);

    let sub_btn = header
        .pointer("/subscriptionButton/subscribeButtonRenderer")
        .unwrap_or(&Value::Null);
    let followed = sub_btn
        .get("subscribed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let subs_text = sub_btn
        .get("subscriberCountText")
        .or_else(|| sub_btn.get("longSubscriberCountText"))
        .map(run_text)
        .unwrap_or_default();
    let followers = parse_compact_count(&subs_text);

    let listeners_text = header
        .get("monthlyListenerCount")
        .map(run_text)
        .unwrap_or_default();
    let listeners = parse_compact_count(&listeners_text);

    let radio_playlist_id = header
        .get("startRadioButton")
        .and_then(|b| watch_endpoint_of(b).or_else(|| b.pointer("/buttonRenderer/navigationEndpoint/watchPlaylistEndpoint")))
        .and_then(|w| w.get("playlistId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut popular = Vec::new();
    let mut albums = Vec::new();
    let mut similar = Vec::new();

    let sections = resp
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for sec in &sections {
        if let Some(shelf) = sec.get("musicShelfRenderer") {
            for item in collect_browse_items(shelf) {
                if let ParsedItem::Track(t, _, _) = item {
                    popular.push(t);
                }
            }
        } else if let Some(carousel) = sec.get("musicCarouselShelfRenderer") {
            let title_lower = carousel
                .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                .map(run_text)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let is_singles = title_lower.contains("single") || title_lower.contains("ep");
            for item in collect_browse_items(carousel) {
                match item {
                    ParsedItem::Album(mut a) => {
                        if is_singles && a.kind == "Album" {
                            a.kind = "Single".to_string();
                        }
                        albums.push(a);
                    }
                    ParsedItem::Artist(ar, _) => similar.push(ar),
                    _ => {}
                }
            }
        }
    }

    let info = m::ArtistInfo {
        item: m::ArtistItem {
            artist_id: channel_id.to_string(),
            uri: format!("ytmusic:artist:{channel_id}"),
            name,
            cover,
            cover_large,
            genres: String::new(),
            followers,
        },
        listeners,
        followed,
        biography,
        header_image,
    };

    ParsedArtist {
        info,
        popular,
        albums,
        similar,
        radio_playlist_id,
    }
}

/// Parsed Playlist browse response (`VL*`).
pub struct ParsedPlaylist {
    pub item: m::PlaylistItem,
    pub tracks: Vec<m::TrackItem>,
    pub continuation: Option<String>,
}

pub fn parse_playlist_browse(playlist_id: &str, resp: &Value) -> ParsedPlaylist {
    let clean_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
    let editable_header = resp.pointer("/header/musicEditablePlaylistDetailHeaderRenderer");
    let can_edit = editable_header.is_some();
    let header = editable_header
        .and_then(|e| e.pointer("/header/musicDetailHeaderRenderer").or_else(|| e.pointer("/header/musicResponsiveHeaderRenderer")))
        .or_else(|| resp.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer"))
        .or_else(|| resp.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer"))
        .or_else(|| resp.pointer("/header/musicDetailHeaderRenderer"))
        .unwrap_or(&Value::Null);

    let title = header.get("title").map(run_text).unwrap_or_default();
    let description = header.get("description").map(run_text).unwrap_or_default();
    let owner = header
        .get("straplineTextOne")
        .map(run_text)
        .unwrap_or_default();
    let thumbs = header
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| header.pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cover = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);

    let secondary = resp
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents")
        .or_else(|| resp.pointer("/contents/singleColumnBrowseResultsRenderer"))
        .or_else(|| resp.get("continuationContents"))
        .or_else(|| resp.get("onResponseReceivedActions"))
        .unwrap_or(resp);

    let tracks: Vec<m::TrackItem> = collect_browse_items(secondary)
        .into_iter()
        .filter_map(|i| match i {
            ParsedItem::Track(t, _, _) => Some(t),
            _ => None,
        })
        .collect();
    let continuation = find_continuation(secondary);

    let item = m::PlaylistItem {
        playlist_id: clean_id.to_string(),
        uri: format!("ytmusic:playlist:{clean_id}"),
        title,
        description,
        track_count: tracks.len() as i64,
        cover,
        owner,
        can_edit,
        ..Default::default()
    };

    ParsedPlaylist {
        item,
        tracks,
        continuation,
    }
}
