//! Core InnerTube item parsers (`musicResponsiveListItemRenderer`, `musicTwoRowItemRenderer`)
//! modeled on Metrolist's `YouTubeItemParser.kt`.

use serde_json::{Value, json};

use md3_model as m;

use crate::artwork::{has_video_thumbnail, pick_best_thumbnail};
use crate::map::{COVER_LARGE_PX, COVER_PX};
use crate::util::duration_ms;

/// Extract concatenated text from `node.runs[].text` or `node.simpleText`.
pub fn run_text(node: &Value) -> String {
    if let Some(runs) = node.get("runs").and_then(Value::as_array) {
        let mut out = String::new();
        for r in runs {
            if let Some(t) = r.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        return out.trim().to_string();
    }
    node.get("simpleText")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Parse compact YouTube counts like `"1.23M subscribers"`, `"450K"`, `"12,345 views"`, `"2.4B"` -> `i64`.
pub fn parse_compact_count(text: &str) -> i64 {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return 0;
    }
    // Take first numeric token (with optional `.` / `,` and trailing K/M/B).
    for token in cleaned.split_whitespace() {
        let t = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != ',');
        if t.is_empty() || !t.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let (num_str, mult) = match t.chars().last() {
            Some('K' | 'k') => (&t[..t.len() - 1], 1_000.0_f64),
            Some('M' | 'm') => (&t[..t.len() - 1], 1_000_000.0_f64),
            Some('B' | 'b') => (&t[..t.len() - 1], 1_000_000_000.0_f64),
            _ => (t, 1.0_f64),
        };
        let normalized = if mult > 1.0 {
            num_str.replace(',', ".")
        } else {
            num_str.replace(',', "")
        };
        if let Ok(n) = normalized.parse::<f64>() {
            return (n * mult).round() as i64;
        }
    }
    0
}

pub fn page_type_of(nav: &Value) -> &str {
    nav.pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub fn browse_id_of(nav: &Value) -> &str {
    nav.pointer("/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub fn browse_params_of(nav: &Value) -> &str {
    nav.pointer("/browseEndpoint/params")
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub fn watch_endpoint_of(node: &Value) -> Option<&Value> {
    if let Some(we) = node.get("watchEndpoint") {
        return Some(we);
    }
    for key in ["navigationEndpoint", "onTap", "playNavigationEndpoint", "innertubeCommand", "command"] {
        if let Some(child) = node.get(key) {
            if let Some(we) = watch_endpoint_of(child) {
                return Some(we);
            }
        }
    }
    None
}

pub fn has_explicit_badge(node: &Value) -> bool {
    for key in ["badges", "subtitleBadges"] {
        if let Some(arr) = node.get(key).and_then(Value::as_array) {
            for b in arr {
                if b.pointer("/musicInlineBadgeRenderer/icon/iconType")
                    .and_then(Value::as_str)
                    == Some("MUSIC_EXPLICIT_BADGE")
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn find_music_video_type(node: &Value) -> Option<&str> {
    match node {
        Value::Object(map) => {
            if let Some(v) = map.get("musicVideoType").and_then(Value::as_str) {
                return Some(v);
            }
            for v in map.values() {
                if let Some(found) = find_music_video_type(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_music_video_type(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

pub fn is_video_type(mvt: Option<&str>) -> bool {
    matches!(
        mvt,
        Some(
            "MUSIC_VIDEO_TYPE_OMV"
                | "MUSIC_VIDEO_TYPE_UGC"
                | "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC_VIDEO"
                | "MUSIC_VIDEO_TYPE_USER_GENERATED"
                | "MUSIC_VIDEO_TYPE_LIVE"
        )
    )
}

pub fn item_thumbnails(item: &Value) -> Vec<Value> {
    item.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| item.pointer("/thumbnail/thumbnails"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

#[derive(Default, Debug)]
pub struct ExtractedMeta {
    pub artists: Vec<m::ArtistRef>,
    pub album_name: String,
    pub album_id: String,
    pub duration_ms: i64,
    pub play_count: i64,
    pub play_count_text: String,
    pub year: i64,
    pub item_type: String,
    pub raw_subtitle: String,
    pub podcast_id: String,
}

/// Classify subtitle/flexColumn runs following Metrolist's `extractMetadata`.
pub fn extract_metadata(runs: &[Value]) -> ExtractedMeta {
    let mut meta = ExtractedMeta::default();
    let mut unlinked: Vec<String> = Vec::new();
    let mut raw_parts: Vec<String> = Vec::new();

    for run in runs {
        let text = run.get("text").and_then(Value::as_str).unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        raw_parts.push(text.to_string());
        if matches!(text, "•" | "&" | "," | "·") {
            continue;
        }

        if let Some(nav) = run.get("navigationEndpoint") {
            let pt = page_type_of(nav);
            let bid = browse_id_of(nav);
            if pt.contains("ALBUM") || pt == "MUSIC_PAGE_TYPE_AUDIOBOOK" || bid.starts_with("MPREb_") {
                if meta.album_name.is_empty() {
                    meta.album_name = text.to_string();
                    meta.album_id = bid.to_string();
                }
                continue;
            }
            if pt.contains("ARTIST") || pt.contains("USER_CHANNEL") || bid.starts_with("UC") {
                meta.artists.push(m::ArtistRef {
                    id: bid.to_string(),
                    name: text.to_string(),
                });
                continue;
            }
            if pt.contains("PODCAST") || bid.starts_with("MPSP") {
                meta.podcast_id = bid.trim_start_matches("MPSP").to_string();
                continue;
            }
        }

        // Unlinked run (may contain " • " internally)
        for seg in text.split(" • ") {
            let seg = seg.trim();
            if seg.is_empty() || matches!(seg, "•" | "&" | ",") {
                continue;
            }
            let lower = seg.to_ascii_lowercase();
            if matches!(lower.as_str(), "song" | "video" | "album" | "single" | "ep" | "playlist" | "artist" | "podcast" | "episode") {
                if meta.item_type.is_empty() {
                    meta.item_type = seg.to_string();
                }
                continue;
            }
            if lower.contains("views")
                || lower.contains("plays")
                || lower.contains("listeners")
                || lower.contains("subscribers")
                || lower.contains("audience")
                || lower.contains("watching")
            {
                let combined = if !seg.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    if let Some(prev) = unlinked.last() {
                        if prev.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                            let num = unlinked.pop().unwrap();
                            format!("{num} {seg}")
                        } else {
                            seg.to_string()
                        }
                    } else {
                        seg.to_string()
                    }
                } else {
                    seg.to_string()
                };
                meta.play_count = parse_compact_count(&combined);
                meta.play_count_text = combined;
                continue;
            }
            if seg.len() == 4 && seg.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(y) = seg.parse::<i64>() {
                    if (1900..=2100).contains(&y) {
                        meta.year = y;
                        continue;
                    }
                }
            }
            if seg.contains(':') {
                let d = duration_ms(seg);
                if d > 0 {
                    meta.duration_ms = d;
                    continue;
                }
            }
            unlinked.push(seg.to_string());
        }
    }

    if meta.artists.is_empty() {
        if let Some(first) = unlinked.first() {
            meta.artists.push(m::ArtistRef {
                id: String::new(),
                name: first.clone(),
            });
            if meta.album_name.is_empty() && unlinked.len() >= 2 {
                if let Some(second) = unlinked.get(1) {
                    if !second.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        meta.album_name = second.clone();
                    }
                }
            }
        }
    }

    meta.raw_subtitle = raw_parts
        .join("")
        .replace("  ", " ")
        .trim()
        .to_string();
    meta
}

/// Parsed InnerTube item (unified for Home, Search, Artist, Album, Playlist, Library).
#[derive(Clone, Debug)]
pub enum ParsedItem {
    Track(m::TrackItem, bool /* is_video */, String /* play_count_text */),
    Album(m::AlbumItem),
    Artist(m::ArtistItem, String /* subtitle */),
    Playlist(m::PlaylistItem, String /* subtitle */),
    Show(m::ShowItem),
    Episode(m::EpisodeItem),
}

impl ParsedItem {
    /// Convert into a Home shelf JSON entry with unified `{kind, id, uri, title, subtitle, cover, ...}`
    /// fields so `HomePage.qml` tiles and Quick Picks rows always have rich subtitles & valid IDs.
    pub fn to_home_json(&self) -> (String, Value) {
        match self {
            ParsedItem::Track(t, is_video, play_text) => {
                let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
                let mut sub_parts = Vec::new();
                if !t.artists.is_empty() {
                    sub_parts.push(t.artists.clone());
                }
                if !play_text.is_empty() {
                    sub_parts.push(play_text.clone());
                } else if !t.album.is_empty() {
                    sub_parts.push(t.album.clone());
                }
                let subtitle = sub_parts.join(" • ");
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!(if *is_video { "video" } else { "track" }));
                    obj.insert("id".into(), json!(t.track_id));
                    obj.insert("subtitle".into(), json!(subtitle));
                    obj.insert("isVideo".into(), json!(*is_video));
                }
                (if *is_video { "video" } else { "track" }.to_string(), v)
            }
            ParsedItem::Album(a) => {
                let mut parts = Vec::new();
                if !a.kind.is_empty() {
                    parts.push(a.kind.clone());
                }
                if !a.artists.is_empty() {
                    parts.push(a.artists.clone());
                }
                if a.year > 0 {
                    parts.push(a.year.to_string());
                }
                let subtitle = parts.join(" • ");
                let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!("album"));
                    obj.insert("id".into(), json!(a.album_id));
                    obj.insert("subtitle".into(), json!(subtitle));
                }
                ("album".to_string(), v)
            }
            ParsedItem::Artist(a, sub) => {
                let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!("artist"));
                    obj.insert("id".into(), json!(a.artist_id));
                    obj.insert("title".into(), json!(a.name));
                    obj.insert("subtitle".into(), json!(sub));
                }
                ("artist".to_string(), v)
            }
            ParsedItem::Playlist(p, sub) => {
                let subtitle = if !sub.is_empty() {
                    sub.clone()
                } else if !p.owner.is_empty() && p.track_count > 0 {
                    format!("{} • {} tracks", p.owner, p.track_count)
                } else if !p.owner.is_empty() {
                    p.owner.clone()
                } else {
                    p.description.clone()
                };
                let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!("playlist"));
                    obj.insert("id".into(), json!(p.playlist_id));
                    obj.insert("subtitle".into(), json!(subtitle));
                }
                ("playlist".to_string(), v)
            }
            ParsedItem::Show(sh) => {
                let mut v = serde_json::to_value(sh).unwrap_or(Value::Null);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!("show"));
                    obj.insert("id".into(), json!(sh.show_id));
                    obj.insert("title".into(), json!(sh.name));
                    obj.insert("subtitle".into(), json!(sh.publisher));
                }
                ("show".to_string(), v)
            }
            ParsedItem::Episode(ep) => {
                let mut v = serde_json::to_value(ep).unwrap_or(Value::Null);
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("kind".into(), json!("episode"));
                    obj.insert("id".into(), json!(ep.episode_id));
                    obj.insert("subtitle".into(), json!(ep.show_name));
                }
                ("episode".to_string(), v)
            }
        }
    }
}

/// Parse a `musicResponsiveListItemRenderer` object.
pub fn parse_responsive_list_item(item: &Value) -> Option<ParsedItem> {
    let flex = item.get("flexColumns").and_then(Value::as_array)?;
    let col0_text = flex
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))?;
    let title = run_text(col0_text);
    if title.is_empty() {
        return None;
    }

    let mut sub_runs: Vec<Value> = Vec::new();
    for col in flex.iter().skip(1) {
        if let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
        {
            sub_runs.extend(runs.iter().cloned());
        }
    }
    let mut meta = extract_metadata(&sub_runs);

    // Fixed column duration fallback
    if meta.duration_ms == 0 {
        if let Some(fixed_text) = item
            .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
        {
            meta.duration_ms = duration_ms(&run_text(fixed_text));
        }
    }

    let thumbs = item_thumbnails(item);
    let cover = pick_best_thumbnail(&thumbs, COVER_PX);
    let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);
    let explicit = has_explicit_badge(item);

    // Extract videoId & setVideoId
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| watch_endpoint_of(item).and_then(|w| w.get("videoId")).and_then(Value::as_str))
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            col0_text
                .pointer("/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .to_string();

    let set_video_id = item
        .pointer("/playlistItemData/playlistSetVideoId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let nav = item
        .get("navigationEndpoint")
        .or_else(|| item.get("onTap"))
        .unwrap_or(&Value::Null);
    let pt = page_type_of(nav);
    let bid = browse_id_of(nav);

    let is_album = !bid.is_empty() && (pt.contains("ALBUM") || bid.starts_with("MPREb_"));
    let mvt = find_music_video_type(item);

    if !video_id.is_empty() && !is_album {
        if mvt.is_some_and(|t| t.contains("PODCAST")) {
            return Some(ParsedItem::Episode(m::EpisodeItem {
                episode_id: video_id.clone(),
                uri: format!("ytmusic:episode:{video_id}"),
                title,
                duration_ms: meta.duration_ms,
                explicit,
                cover,
                cover_large,
                show_id: meta.podcast_id,
                show_name: meta.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
                ..Default::default()
            }));
        }
        let artists_str = meta
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let is_video = is_video_type(mvt) || has_video_thumbnail(&thumbs);
        return Some(ParsedItem::Track(
            m::TrackItem {
                track_id: video_id.clone(),
                album_id: meta.album_id,
                title,
                artists: artists_str,
                artist_refs: meta.artists,
                album: meta.album_name,
                cover,
                cover_large,
                duration_ms: meta.duration_ms,
                explicit,
                available: true,
                uri: format!("ytmusic:track:{video_id}"),
                play_count: meta.play_count,
                set_video_id,
                ..Default::default()
            },
            is_video,
            meta.play_count_text,
        ));
    }

    if !bid.is_empty() {
        return classify_browse_item(bid, pt, title, meta, cover, cover_large, explicit);
    }
    None
}

/// Parse a `musicTwoRowItemRenderer` object.
pub fn parse_two_row_item(item: &Value) -> Option<ParsedItem> {
    let title = item.get("title").map(run_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let sub_runs = item
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let meta = extract_metadata(&sub_runs);
    let thumbs = item_thumbnails(item);
    let cover = pick_best_thumbnail(&thumbs, COVER_PX);
    let cover_large = pick_best_thumbnail(&thumbs, COVER_LARGE_PX);
    let explicit = has_explicit_badge(item);

    let nav = item
        .get("navigationEndpoint")
        .or_else(|| item.get("onTap"))
        .unwrap_or(&Value::Null);
    let bid = browse_id_of(nav);
    let pt = page_type_of(nav);
    let video_id = watch_endpoint_of(nav)
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str)
        .unwrap_or("");

    if !video_id.is_empty() {
        let mvt = find_music_video_type(item);
        let aspect_ratio = item.get("aspectRatio").and_then(Value::as_str);
        let ar_is_video = aspect_ratio
            == Some("MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_RECTANGLE_16_9");
        let ar_is_square =
            aspect_ratio == Some("MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_SQUARE");
        let artists_str = meta
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let is_video = ar_is_video || (!ar_is_square && (is_video_type(mvt) || has_video_thumbnail(&thumbs)));
        return Some(ParsedItem::Track(
            m::TrackItem {
                track_id: video_id.to_string(),
                album_id: meta.album_id,
                title,
                artists: artists_str,
                artist_refs: meta.artists,
                album: meta.album_name,
                cover,
                cover_large,
                duration_ms: meta.duration_ms,
                explicit,
                available: true,
                uri: format!("ytmusic:track:{video_id}"),
                play_count: meta.play_count,
                ..Default::default()
            },
            is_video,
            meta.play_count_text,
        ));
    }

    if !bid.is_empty() {
        return classify_browse_item(bid, pt, title, meta, cover, cover_large, explicit);
    }
    None
}

fn classify_browse_item(
    bid: &str,
    pt: &str,
    title: String,
    meta: ExtractedMeta,
    cover: String,
    cover_large: String,
    explicit: bool,
) -> Option<ParsedItem> {
    if bid.starts_with("MPED") || pt.contains("PODCAST_EPISODE") || pt == "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE" {
        let id = bid.trim_start_matches("MPED").to_string();
        return Some(ParsedItem::Episode(m::EpisodeItem {
            episode_id: id.clone(),
            uri: format!("ytmusic:episode:{id}"),
            title,
            duration_ms: meta.duration_ms,
            explicit,
            cover,
            cover_large,
            show_id: meta.podcast_id,
            show_name: meta.artists.first().map(|a| a.name.clone()).unwrap_or_default(),
            ..Default::default()
        }));
    }
    if bid.starts_with("MPSP") || pt.contains("PODCAST") {
        let id = bid.trim_start_matches("MPSP").to_string();
        return Some(ParsedItem::Show(m::ShowItem {
            show_id: id.clone(),
            uri: format!("ytmusic:show:{id}"),
            name: title,
            publisher: meta.artists.first().map(|a| a.name.clone()).unwrap_or(meta.raw_subtitle),
            cover,
            cover_large,
            explicit,
            ..Default::default()
        }));
    }
    if pt.contains("ARTIST") || pt.contains("USER_CHANNEL") || bid.starts_with("UC") {
        return Some(ParsedItem::Artist(
            m::ArtistItem {
                artist_id: bid.to_string(),
                uri: format!("ytmusic:artist:{bid}"),
                name: title,
                cover,
                cover_large,
                followers: meta.play_count,
                ..Default::default()
            },
            meta.play_count_text,
        ));
    }
    if pt.contains("ALBUM") || bid.starts_with("MPREb_") || bid.contains("release_detail") {
        let artists_str = meta
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let kind = if meta.item_type.is_empty() {
            "Album".to_string()
        } else {
            meta.item_type
        };
        return Some(ParsedItem::Album(m::AlbumItem {
            album_id: bid.to_string(),
            uri: format!("ytmusic:album:{bid}"),
            title,
            artists: artists_str,
            artist_refs: meta.artists,
            year: meta.year,
            kind,
            cover,
            cover_large,
            explicit,
            ..Default::default()
        }));
    }
    if pt.contains("PLAYLIST") || bid.starts_with("VL") || bid.starts_with("PL") || bid.starts_with("RD") {
        let clean_id = bid.strip_prefix("VL").unwrap_or(bid).to_string();
        let owner = meta.artists.first().map(|a| a.name.clone()).unwrap_or_default();
        return Some(ParsedItem::Playlist(
            m::PlaylistItem {
                playlist_id: clean_id.clone(),
                uri: format!("ytmusic:playlist:{clean_id}"),
                title,
                cover,
                owner,
                ..Default::default()
            },
            meta.raw_subtitle,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compact_counts() {
        assert_eq!(parse_compact_count("1.23M subscribers"), 1_230_000);
        assert_eq!(parse_compact_count("450K plays"), 450_000);
        assert_eq!(parse_compact_count("12,345 views"), 12_345);
    }

    #[test]
    fn parses_responsive_track_with_artist_and_album_links() {
        let row = json!({
            "playlistItemData": { "videoId": "vid123", "playlistSetVideoId": "set9" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Instant Crush" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                    { "text": "Daft Punk", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCdp", "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ARTIST" } } } } },
                    { "text": " • " },
                    { "text": "Random Access Memories", "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_ram", "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ALBUM" } } } } }
                ] } } }
            ],
            "fixedColumns": [
                { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{ "text": "5:37" }] } } }
            ],
            "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": "https://lh3.googleusercontent.com/x=w60-h60-l90-rj", "width": 60, "height": 60 }] } } }
        });
        let ParsedItem::Track(t, _, _) = parse_responsive_list_item(&row).expect("track") else {
            panic!("expected track");
        };
        assert_eq!(t.track_id, "vid123");
        assert_eq!(t.title, "Instant Crush");
        assert_eq!(t.artists, "Daft Punk");
        assert_eq!(t.artist_refs[0].id, "UCdp");
        assert_eq!(t.album, "Random Access Memories");
        assert_eq!(t.album_id, "MPREb_ram");
        assert_eq!(t.duration_ms, 337_000);
        assert_eq!(t.set_video_id, "set9");
        assert_eq!(t.cover, "https://lh3.googleusercontent.com/x=s300-l90-rj");
    }

    #[test]
    fn parses_two_row_live_station_with_split_watching_runs_and_16_9() {
        let item = json!({
            "title": { "runs": [{ "text": "39ch | HATSUNE MIKU STATION" }] },
            "aspectRatio": "MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_RECTANGLE_16_9",
            "subtitle": { "runs": [
                { "text": "Hatsune Miku", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCJwGWV914kBlV4dKRn7AEFA", "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_USER_CHANNEL" } } } } },
                { "text": " • " },
                { "text": "57" },
                { "text": " watching" }
            ] },
            "navigationEndpoint": { "watchEndpoint": { "videoId": "live123" } },
            "thumbnailRenderer": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": "https://i.ytimg.com/vi/live123/hqdefault.jpg", "width": 400, "height": 225 }] } } }
        });
        let parsed = parse_two_row_item(&item).expect("live station");
        let (kind, val) = parsed.to_home_json();
        assert_eq!(kind, "video");
        assert_eq!(val["isVideo"], json!(true));
        assert_eq!(val["subtitle"], json!("Hatsune Miku • 57 watching"));
    }
}
