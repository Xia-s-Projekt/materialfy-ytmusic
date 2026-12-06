//! InnerTube player stream resolver modeled on Metrolist / innertubex.
//!
//! Primary fast path: `VISIONOS_0_1` (with `visitorData`) returns unciphered,
//! unthrottled plain `url` audio formats without needing JS deciphering or PO tokens.
//! Fallbacks: `ANDROID_KIDS` (for made-for-kids tracks) and `IOS_PRODUCER` (progressive AAC).

use serde_json::{Value, json};

use crate::artwork::pick_best_thumbnail;
use crate::client::YtError;
use crate::innertube_client::{ANDROID_KIDS, ClientProfile, IOS_PRODUCER, InnerTubeClient, VISIONOS_0_1};

/// Rank an audio MIME type for rodio/symphonia decoding (AAC-LC preferred over HE-AAC / WebM).
fn rank(mime: &str) -> u8 {
    if mime.contains("mp4a.40.2") {
        4
    } else if mime.starts_with("audio/mp4") {
        3
    } else if mime.starts_with("video/mp4") && mime.contains("mp4a") {
        // Progressive muxed fallback (IOS_PRODUCER itag 18)
        2
    } else if mime.contains("opus") || mime.contains("webm") {
        1
    } else {
        0
    }
}

pub struct PickedAudio {
    pub url: String,
    pub bitrate: u32,
    pub mime: String,
    pub content_length: u64,
}

pub struct PickedVideo {
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub bitrate: u32,
    pub mime: String,
}

fn video_codec_rank(mime: &str) -> u8 {
    if mime.starts_with("video/mp4") && mime.contains("avc1") {
        3
    } else if mime.starts_with("video/mp4") {
        2
    } else if mime.starts_with("video/webm") {
        1
    } else {
        0
    }
}

/// Collect all available landscape (`width > height`) plain-URL video formats deduplicated by height
/// and sorted descending (e.g. 2160p, 1440p, 1080p, 720p, 480p, 360p).
/// Prefers H.264 (`avc1`) MP4 per height, falling back to other MP4 / WebM.
/// Returns empty for audio-only Art Tracks (`MUSIC_VIDEO_TYPE_ATV` / `MUSIC_VIDEO_TYPE_PRIVATELY_OWNED_TRACK`).
pub fn pick_video_qualities(data: &Value) -> Vec<PickedVideo> {
    if let Some(mvt) = data.pointer("/videoDetails/musicVideoType").and_then(Value::as_str) {
        if matches!(mvt, "MUSIC_VIDEO_TYPE_ATV" | "MUSIC_VIDEO_TYPE_PRIVATELY_OWNED_TRACK") {
            return Vec::new();
        }
    }
    let Some(streaming) = data.get("streamingData") else {
        return Vec::new();
    };
    let mut by_height: std::collections::BTreeMap<u32, (PickedVideo, u8)> = std::collections::BTreeMap::new();

    let mut scan = |arr: &[Value]| {
        for fmt in arr {
            let mime = fmt.get("mimeType").and_then(Value::as_str).unwrap_or("");
            if !mime.starts_with("video/") {
                continue;
            }
            let Some(url) = fmt.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
                continue;
            };
            let r = video_codec_rank(mime);
            if r == 0 {
                continue;
            }
            let width = fmt.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fmt.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
            if width <= height || height == 0 {
                continue;
            }
            let bitrate = fmt.get("bitrate").and_then(Value::as_u64).unwrap_or(0) as u32;
            let replace = match by_height.get(&height) {
                None => true,
                Some((cur, cur_rank)) => r > *cur_rank || (r == *cur_rank && bitrate > cur.bitrate),
            };
            if replace {
                by_height.insert(
                    height,
                    (
                        PickedVideo {
                            url: url.to_string(),
                            width,
                            height,
                            bitrate,
                            mime: mime.to_string(),
                        },
                        r,
                    ),
                );
            }
        }
    };

    if let Some(adaptive) = streaming.get("adaptiveFormats").and_then(Value::as_array) {
        scan(adaptive);
    }
    if let Some(progressive) = streaming.get("formats").and_then(Value::as_array) {
        scan(progressive);
    }
    by_height.into_values().rev().map(|(v, _)| v).collect()
}

/// Pick the best plain-URL video format from `streamingData` (adaptiveFormats first, then formats).
/// Prefers H.264 (`avc1`) MP4 up to 720p for fast startup and smooth decoding in Qt6 Multimedia.
/// Returns `None` for audio-only Art Tracks (`MUSIC_VIDEO_TYPE_ATV` / `MUSIC_VIDEO_TYPE_PRIVATELY_OWNED_TRACK`)
/// and rejects square static-cover streams (`width <= height`).
pub fn pick_video(data: &Value) -> Option<PickedVideo> {
    if let Some(mvt) = data.pointer("/videoDetails/musicVideoType").and_then(Value::as_str) {
        if matches!(mvt, "MUSIC_VIDEO_TYPE_ATV" | "MUSIC_VIDEO_TYPE_PRIVATELY_OWNED_TRACK") {
            return None;
        }
    }
    let streaming = data.get("streamingData")?;
    let mut best: Option<(PickedVideo, u8, bool)> = None;

    let scan = |arr: &[Value], best: &mut Option<(PickedVideo, u8, bool)>| {
        for fmt in arr {
            let mime = fmt.get("mimeType").and_then(Value::as_str).unwrap_or("");
            if !mime.starts_with("video/") {
                continue;
            }
            let Some(url) = fmt.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
                continue;
            };
            let r = video_codec_rank(mime);
            if r == 0 {
                continue;
            }
            let width = fmt.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fmt.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
            if width <= height {
                continue;
            }
            let bitrate = fmt.get("bitrate").and_then(Value::as_u64).unwrap_or(0) as u32;
            let within_cap = height <= 720;

            let better = match best {
                None => true,
                Some((cur, cur_rank, cur_cap)) => {
                    if within_cap != *cur_cap {
                        within_cap
                    } else if r != *cur_rank {
                        r > *cur_rank
                    } else if height != cur.height {
                        if within_cap { height > cur.height } else { height < cur.height }
                    } else {
                        bitrate > cur.bitrate
                    }
                }
            };
            if better {
                *best = Some((
                    PickedVideo {
                        url: url.to_string(),
                        width,
                        height,
                        bitrate,
                        mime: mime.to_string(),
                    },
                    r,
                    within_cap,
                ));
            }
        }
    };

    if let Some(adaptive) = streaming.get("adaptiveFormats").and_then(Value::as_array) {
        scan(adaptive, &mut best);
    }
    if best.is_none() {
        if let Some(progressive) = streaming.get("formats").and_then(Value::as_array) {
            scan(progressive, &mut best);
        }
    }
    best.map(|(p, _, _)| p)
}

/// Pick the best plain-URL audio format from `streamingData` (adaptiveFormats first, then formats).
pub fn pick_audio(data: &Value) -> Option<PickedAudio> {
    let streaming = data.get("streamingData")?;
    let mut best: Option<(PickedAudio, u8)> = None;

    let scan = |arr: &[Value], allow_progressive: bool, best: &mut Option<(PickedAudio, u8)>| {
        for fmt in arr {
            let mime = fmt.get("mimeType").and_then(Value::as_str).unwrap_or("");
            if !mime.starts_with("audio/") && !(allow_progressive && mime.starts_with("video/mp4") && mime.contains("mp4a")) {
                continue;
            }
            let Some(url) = fmt.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
                continue;
            };
            let bitrate = fmt
                .get("bitrate")
                .or_else(|| fmt.get("audioBitrate"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32;
            let content_length = fmt
                .get("contentLength")
                .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
                .unwrap_or(0);
            let r = rank(mime);
            let better = match best {
                None => r > 0,
                Some((cur, cur_rank)) => r > *cur_rank || (r == *cur_rank && bitrate > cur.bitrate),
            };
            if better {
                *best = Some((
                    PickedAudio {
                        url: url.to_string(),
                        bitrate,
                        mime: mime.to_string(),
                        content_length,
                    },
                    r,
                ));
            }
        }
    };

    if let Some(adaptive) = streaming.get("adaptiveFormats").and_then(Value::as_array) {
        scan(adaptive, false, &mut best);
    }
    if best.is_none() {
        if let Some(progressive) = streaming.get("formats").and_then(Value::as_array) {
            scan(progressive, true, &mut best);
        }
    }
    best.map(|(p, _)| p)
}

/// Resolve an audio stream URL using Metrolist's tokenless direct client order:
/// `VISIONOS_0_1` -> `ANDROID_KIDS` -> `IOS_PRODUCER`.
pub async fn stream_url_with(it: &InnerTubeClient, video_id: &str) -> Result<Value, YtError> {
    let profiles: [(ClientProfile, bool); 3] = [
        (VISIONOS_0_1, false),  // send_cdn_headers = false (Metrolist InnerTubeExtractor.kt:1948)
        (ANDROID_KIDS, true),
        (IOS_PRODUCER, true),
    ];

    let mut last_err: Option<YtError> = None;
    for (profile, send_cdn_headers) in profiles {
        match it.player(profile, video_id).await {
            Ok(data) => {
                if let Some(picked) = pick_audio(&data) {
                    let mut out = json!({
                        "url": picked.url,
                        "bitrate": picked.bitrate,
                        "mime": picked.mime,
                        "contentLength": picked.content_length,
                        "sendCdnHeaders": send_cdn_headers,
                        "client": profile.client_name,
                    });
                    if let Some(video) = pick_video(&data) {
                        if let Some(map) = out.as_object_mut() {
                            map.insert("videoUrl".to_string(), Value::from(video.url));
                            map.insert("videoMime".to_string(), Value::from(video.mime));
                            map.insert("videoWidth".to_string(), Value::from(video.width));
                            map.insert("videoHeight".to_string(), Value::from(video.height));
                        }
                    }
                    let qualities = pick_video_qualities(&data);
                    if !qualities.is_empty() {
                        if let Some(map) = out.as_object_mut() {
                            let arr: Vec<Value> = qualities
                                .into_iter()
                                .map(|q| {
                                    json!({
                                        "height": q.height,
                                        "label": format!("{}p", q.height),
                                        "url": q.url,
                                    })
                                })
                                .collect();
                            map.insert("videoQualities".to_string(), Value::Array(arr));
                        }
                    }
                    if let Some(meta) = video_details(&data) {
                        if let Some(map) = out.as_object_mut() {
                            for (k, v) in meta {
                                map.insert(k.to_string(), v);
                            }
                        }
                    }
                    return Ok(out);
                }
                let status = data
                    .pointer("/playabilityStatus/status")
                    .and_then(Value::as_str)
                    .unwrap_or("UNKNOWN");
                let reason = data
                    .pointer("/playabilityStatus/reason")
                    .and_then(Value::as_str)
                    .unwrap_or(status);
                last_err = Some(YtError::Remote(format!("InnerTube ({}): {reason}", profile.client_name)));
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| YtError::Remote("No playable audio from InnerTube".into())))
}

/// Convenience wrapper for standalone callers without an existing `InnerTubeClient`.
pub async fn stream_url(video_id: &str) -> Result<Value, YtError> {
    let it = InnerTubeClient::new(None);
    stream_url_with(&it, video_id).await
}

/// Metadata only (`title`, `artist`, `cover`, `durationMs`).
pub async fn video_details_with(it: &InnerTubeClient, video_id: &str) -> Result<Value, YtError> {
    let data = it.player(VISIONOS_0_1, video_id).await?;
    let meta = video_details(&data).unwrap_or_default();
    let mut out = serde_json::Map::new();
    for (k, v) in meta {
        out.insert(k.to_string(), v);
    }
    Ok(Value::Object(out))
}

fn video_details(data: &Value) -> Option<Vec<(&'static str, Value)>> {
    let details = data.get("videoDetails")?;
    let title = details.get("title").and_then(Value::as_str).filter(|t| !t.is_empty())?;
    let author = details.get("author").and_then(Value::as_str).unwrap_or("");
    let artist = author.strip_suffix(" - Topic").unwrap_or(author);
    let duration_ms = details
        .get("lengthSeconds")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<i64>().ok())
        .map(|s| s * 1000)
        .unwrap_or(0);
    let cover = details
        .pointer("/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .map(|thumbs| pick_best_thumbnail(thumbs, crate::map::COVER_LARGE_PX))
        .unwrap_or_default();
    let mut out = vec![("title", Value::from(title))];
    if !artist.is_empty() {
        out.push(("artist", Value::from(artist)));
    }
    if duration_ms > 0 {
        out.push(("durationMs", Value::from(duration_ms)));
    }
    if !cover.is_empty() {
        out.push(("cover", Value::from(cover)));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_aac_lc_over_opus_and_he_aac() {
        let data = json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "audio/webm; codecs=\"opus\"", "url": "https://x/opus", "bitrate": 192000 },
                    { "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "url": "https://x/he", "bitrate": 256000 },
                    { "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "https://x/aac", "bitrate": 128000, "contentLength": "3456789" },
                    { "mimeType": "video/mp4", "url": "https://x/vid", "bitrate": 0 }
                ]
            }
        });
        let p = pick_audio(&data).expect("picks");
        assert_eq!(p.url, "https://x/aac");
        assert_eq!(p.bitrate, 128000);
        assert_eq!(p.content_length, 3456789);
    }

    #[test]
    fn ignores_ciphered_formats() {
        let data = json!({
            "streamingData": { "adaptiveFormats": [
                { "mimeType": "audio/mp4", "signatureCipher": "s=abc", "bitrate": 128000 }
            ]}
        });
        assert!(pick_audio(&data).is_none());
    }

    #[test]
    fn picks_h264_mp4_up_to_720p() {
        let data = json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "video/webm; codecs=\"vp9\"", "url": "https://x/vp9", "width": 1280, "height": 720, "bitrate": 1500000 },
                    { "mimeType": "video/mp4; codecs=\"avc1.64001f\"", "url": "https://x/avc720", "width": 1280, "height": 720, "bitrate": 1500000 },
                    { "mimeType": "video/mp4; codecs=\"avc1.640028\"", "url": "https://x/avc1080", "width": 1920, "height": 1080, "bitrate": 3000000 },
                    { "mimeType": "video/mp4; codecs=\"av01.0.12M.08\"", "url": "https://x/4k", "width": 3840, "height": 2160, "bitrate": 8000000 }
                ]
            }
        });
        let v = pick_video(&data).expect("picks video");
        assert_eq!(v.url, "https://x/avc720");
        assert_eq!(v.height, 720);
    }

    #[test]
    fn pick_video_falls_back_to_progressive() {
        let data = json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "https://x/aac", "bitrate": 128000 }
                ],
                "formats": [
                    { "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"", "url": "https://x/prog360", "width": 640, "height": 360, "bitrate": 500000 }
                ]
            }
        });
        let v = pick_video(&data).expect("picks progressive");
        assert_eq!(v.url, "https://x/prog360");
        assert_eq!(v.height, 360);
    }

    #[test]
    fn pick_video_skips_atv_and_square_static_covers() {
        let atv = json!({
            "videoDetails": { "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" },
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "video/mp4; codecs=\"avc1.64001f\"", "url": "https://x/atv", "width": 1280, "height": 720, "bitrate": 1500000 }
                ]
            }
        });
        assert!(pick_video(&atv).is_none());

        let square = json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "video/mp4; codecs=\"avc1.64001f\"", "url": "https://x/sq", "width": 720, "height": 720, "bitrate": 1000000 }
                ]
            }
        });
        assert!(pick_video(&square).is_none());
    }

    #[test]
    fn pick_video_qualities_dedupes_and_sorts_descending() {
        let data = json!({
            "streamingData": {
                "adaptiveFormats": [
                    { "mimeType": "video/mp4; codecs=\"avc1.4d401e\"", "url": "https://x/480", "width": 854, "height": 480, "bitrate": 700000 },
                    { "mimeType": "video/webm; codecs=\"vp9\"", "url": "https://x/720vp9", "width": 1280, "height": 720, "bitrate": 1600000 },
                    { "mimeType": "video/mp4; codecs=\"avc1.64001f\"", "url": "https://x/720avc", "width": 1280, "height": 720, "bitrate": 1500000 },
                    { "mimeType": "video/mp4; codecs=\"avc1.640028\"", "url": "https://x/1080", "width": 1920, "height": 1080, "bitrate": 3000000 }
                ]
            }
        });
        let qs = pick_video_qualities(&data);
        let heights: Vec<u32> = qs.iter().map(|q| q.height).collect();
        assert_eq!(heights, vec![1080, 720, 480]);
        assert_eq!(qs[1].url, "https://x/720avc");
    }
}
