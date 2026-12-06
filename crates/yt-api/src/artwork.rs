//! Metrolist-grade YouTube Music artwork selection and URL resizing.
//!
//! - Picks the largest thumbnail by pixel area (`width * height`).
//! - Upgrades `lh3.googleusercontent.com` / `yt3.googleusercontent.com` / `yt3.ggpht.com`
//!   tiny `=w60-h60` / `=w120-h120` URLs to crisp target sizes (`300`, `544`, `640`, `1200`),
//!   avoiding Google's HTTP 400 when the `-s-` flag is present in the trailing suffix.
//! - Normalizes `i.ytimg.com/vi/<id>/...` URLs by stripping `?sqp=...` and using clean
//!   bar-free 16:9 `mqdefault.jpg` / `maxresdefault.jpg` (never letterboxed `hqdefault`/`sddefault`).

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

fn google_size_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"=(?:s(\d+)|w(\d+)(?:-[^-?#=]+)*-h\d+)([^?#]*)").expect("valid google regex")
    })
}

fn ytimg_vi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(/vi(?:_webp)?/[^/?#]+/)(mqdefault|hqdefault|sddefault|hq720|maxresdefault)(\.(?:jpg|webp))(?:[?#].*)?$")
            .expect("valid ytimg regex")
    })
}

fn is_google_artwork_host(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host.ends_with(".googleusercontent.com")
        || host == "googleusercontent.com"
        || host.ends_with(".ggpht.com")
        || host == "ggpht.com"
}

fn is_ytimg_host(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "i.ytimg.com" || host.ends_with(".ytimg.com")
}

/// Resize/sanitize a YouTube Music artwork URL to `target_px` (clamped to `1..=2400`).
pub fn resize_artwork(url: &str, target_px: u32) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    let url = if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.to_string()
    };
    let px = target_px.clamp(1, 2400);

    if is_ytimg_host(&url) && url.contains("/vi") {
        let re = ytimg_vi_re();
        if let Some(caps) = re.captures(&url) {
            let prefix = &url[..caps.get(0).map_or(0, |m| m.start())];
            let path = &caps[1];
            let rendition = &caps[2];
            let ext = &caps[3];
            // Never use hqdefault/sddefault (they bake 4:3 black bars into 16:9 videos).
            let chosen = if px > 480 && (rendition == "maxresdefault" || rendition == "hq720") {
                rendition
            } else {
                "mqdefault"
            };
            return format!("{prefix}{path}{chosen}{ext}");
        }
    }

    if is_google_artwork_host(&url) || is_ytimg_host(&url) {
        let re = google_size_re();
        if let Some(caps) = re.captures(&url) {
            let full = caps.get(0).unwrap();
            let suffix = caps.get(3).map_or("", |m| m.as_str());
            let has_standalone_s = suffix.split('-').any(|tok| tok == "s");
            let replacement = if has_standalone_s {
                format!("=w{px}-h{px}{suffix}")
            } else {
                format!("=s{px}{suffix}")
            };
            let mut out = String::with_capacity(url.len() + 16);
            out.push_str(&url[..full.start()]);
            out.push_str(&replacement);
            out.push_str(&url[full.end()..]);
            return out;
        }
        if is_google_artwork_host(&url) {
            // No size suffix at all: append `=s{px}` before `?` or `#`.
            if let Some(idx) = url.find(['?', '#']) {
                return format!("{}=s{px}{}", &url[..idx], &url[idx..]);
            }
            return format!("{url}=s{px}");
        }
    }

    url
}

/// Pick the best thumbnail from a `thumbnails` JSON array (largest area, later entry wins ties)
/// and rewrite it to `target_px`.
pub fn pick_best_thumbnail(thumbnails: &[Value], target_px: u32) -> String {
    if thumbnails.is_empty() {
        return String::new();
    }
    let mut best_url = "";
    let mut best_score: u64 = 0;
    for t in thumbnails {
        let url = t.get("url").and_then(Value::as_str).unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = t.get("height").and_then(Value::as_u64).unwrap_or(0);
        let score = if w > 0 && h > 0 { w.saturating_mul(h) } else { w.max(h) };
        if best_url.is_empty() || score >= best_score {
            best_url = url;
            best_score = score;
        }
    }
    if best_url.is_empty() {
        String::new()
    } else {
        resize_artwork(best_url, target_px)
    }
}

/// True if any thumbnail in the array is landscape (`width > height > 0`), indicating a video.
pub fn has_video_thumbnail(thumbnails: &[Value]) -> bool {
    thumbnails.iter().any(|t| {
        let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
        let h = t.get("height").and_then(Value::as_u64).unwrap_or(0);
        w > h && h > 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_google_w60_h60_to_target_size() {
        let u = "https://lh3.googleusercontent.com/abc123=w60-h60-l90-rj";
        assert_eq!(
            resize_artwork(u, 544),
            "https://lh3.googleusercontent.com/abc123=s544-l90-rj"
        );
    }

    #[test]
    fn avoids_google_http_400_when_standalone_s_flag_present() {
        let u = "https://lh3.googleusercontent.com/abc123=w60-h60-s-l90-rj";
        assert_eq!(
            resize_artwork(u, 544),
            "https://lh3.googleusercontent.com/abc123=w544-h544-s-l90-rj"
        );
    }

    #[test]
    fn normalizes_ytimg_video_thumbnails_and_strips_sqp() {
        let u = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg?sqp=-oaymwE&rs=AOn4";
        assert_eq!(
            resize_artwork(u, 300),
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg"
        );
    }

    #[test]
    fn appends_size_when_google_url_has_no_suffix() {
        let u = "https://yt3.ggpht.com/xyz";
        assert_eq!(resize_artwork(u, 300), "https://yt3.ggpht.com/xyz=s300");
    }
}
