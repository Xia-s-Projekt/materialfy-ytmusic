//! Native Rust YouTube Music client backed by `InnerTubeClient`, with
//! optional `yt-dlp` fallback for cipher-only/age-restricted audio downloads.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;
use yt_auth::{SessionData, Store};

#[cfg(windows)]
mod google;

use crate::innertube_client::{ANDROID_MUSIC_LYRICS, InnerTubeClient, WEB_REMIX};
use crate::parsers::{
    account::{AccountProfile, is_logged_out, parse_account_menu},
    browse::{
        ParsedAlbum, ParsedArtist, ParsedPlaylist, collect_browse_items, parse_album_browse,
        parse_artist_browse, parse_playlist_browse,
    },
    home::{HomePage, parse_home_page},
    item::ParsedItem,
    lyrics::{ParsedLyrics, extract_lyrics_browse_id, parse_lyrics_response},
    radio::{RadioQueuePage, parse_next_queue},
    search::{ParsedSearch, filter_params, parse_search_response},
};

#[derive(Clone, Debug, Error, PartialEq)]
pub enum YtError {
    #[error("Sign in to YouTube Music first")]
    NotSignedIn,
    #[error("vendored ytmusicapi missing next to the bridge (Python 3 is required)")]
    PythonMissing,
    #[error("Cannot reach YouTube Music: {0}")]
    Network(String),
    #[error("YouTube Music returned an error: {0}")]
    Remote(String),
    #[error("YouTube Music sent an unreadable response")]
    Decode,
}

impl YtError {
    pub fn user_text(&self) -> String {
        match self {
            YtError::NotSignedIn => "Sign in to YouTube Music first".to_string(),
            YtError::PythonMissing => "Embedded YouTube Music helper is missing".to_string(),
            YtError::Network(_) => "Can't reach YouTube Music — check your network".to_string(),
            YtError::Remote(message) => {
                if message.contains("authentication")
                    || message.contains("Please provide authentication")
                {
                    "Sign in to YouTube Music first".to_string()
                } else {
                    format!("YouTube Music: {message}")
                }
            }
            YtError::Decode => "YouTube Music sent a response we couldn't read".to_string(),
        }
    }
}

pub type Result<T> = std::result::Result<T, YtError>;

#[derive(Clone, Debug)]
pub enum SessionCheck {
    SignedIn(AccountProfile),
    Expired,
}

fn bridge_path() -> PathBuf {
    if let Some(p) = std::env::var_os("MATERIALFY_YT_BRIDGE") {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let cand = ancestor.join("crates").join("yt-api").join("python").join("yt_bridge.py");
            if cand.is_file() {
                return cand;
            }
            let cand2 = ancestor.join("yt_bridge.py");
            if cand2.is_file() {
                return cand2;
            }
        }
    }
    PathBuf::from("crates/yt-api/python/yt_bridge.py")
}

fn python_bin() -> String {
    if let Ok(p) = std::env::var("MATERIALFY_PYTHON") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    if cfg!(windows) {
        // Windows Python installs provide `python`, not `python3` (the latter usually
        // resolves to the Microsoft Store stub in WindowsApps, which cannot run the bridge).
        return "python".to_string();
    }
    for cand in ["/usr/bin/python3", "/usr/local/bin/python3", "/bin/python3"] {
        if std::path::Path::new(cand).is_file() {
            return cand.to_string();
        }
    }
    "python3".to_string()
}

fn vendor_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("MATERIALFY_YT_VENDOR") {
        return PathBuf::from(p);
    }
    if let Some(parent) = bridge_path().parent() {
        return parent.join("vendor");
    }
    PathBuf::from("crates/yt-api/python/vendor")
}

#[derive(Clone)]
pub struct YtClient {
    #[cfg(windows)]
    google: google::DataApi,
    headers: Option<PathBuf>,
    http_proxy: Option<String>,
    inner: InnerTubeClient,
}

impl YtClient {
    pub fn new(headers: Option<PathBuf>) -> Self {
        let store = headers
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(|dir| Store::new(dir.to_path_buf()));
        let inner = InnerTubeClient::new(store);
        Self {
            #[cfg(windows)]
            google: Default::default(),
            headers,
            http_proxy: None,
            inner,
        }
    }

    pub fn with_store(store: Store) -> Self {
        let headers = Some(store.file_path());
        let inner = InnerTubeClient::new(Some(store));
        Self {
            #[cfg(windows)]
            google: Default::default(),
            headers,
            http_proxy: None,
            inner,
        }
    }

    pub fn with_proxy(mut self, proxy: Option<String>) -> Self {
        self.http_proxy = proxy;
        self
    }

    pub fn headers_path(&self) -> Option<&PathBuf> {
        self.headers.as_ref()
    }

    pub fn innertube(&self) -> &InnerTubeClient {
        &self.inner
    }

    pub async fn reload_session(&self) {
        self.inner.reload_from_store().await;
    }

    pub async fn set_session(&self, data: SessionData) {
        self.inner.set_session(data).await;
    }

    pub async fn clear_session(&self) {
        #[cfg(windows)]
        self.google.clear().await;
        self.inner.clear_session().await;
    }

    pub fn http(&self) -> crate::http::Http {
        crate::http::Http::default()
    }

    pub fn web_api_limits(&self) -> tokio::sync::watch::Receiver<crate::http::WebApiLimits> {
        let (tx, rx) = tokio::sync::watch::channel(crate::http::WebApiLimits::default());
        let _ = tx;
        rx
    }

    /// Metrolist-grade session verification:
    /// - Calls `account/account_menu`.
    /// - On HTTP 401/403, waits 1 second and confirms with a second call before returning `Expired`.
    /// - On HTTP 200, checks `is_logged_out(responseContext)` and parses `activeAccountHeaderRenderer`.
    /// - Transient network/5xx errors return `Err(YtError::Network(_))` so callers NEVER log the user out.
    pub async fn verify_session(&self) -> Result<SessionCheck> {
        #[cfg(windows)]
        if let Some(saved) = self.inner.session_snapshot().await.google_session() {
            return self.google.account(saved).await;
        }
        let (status, body) = self.inner.account_menu().await?;
        if status == 401 || status == 403 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let (status2, body2) = self.inner.account_menu().await?;
            if status2 == 401 || status2 == 403 || is_logged_out(&body2) {
                return Ok(SessionCheck::Expired);
            }
            if let Some(profile) = parse_account_menu(&body2) {
                return Ok(SessionCheck::SignedIn(profile));
            }
            return Ok(SessionCheck::Expired);
        }
        if is_logged_out(&body) {
            return Ok(SessionCheck::Expired);
        }
        if let Some(profile) = parse_account_menu(&body) {
            return Ok(SessionCheck::SignedIn(profile));
        }
        Ok(SessionCheck::Expired)
    }

    pub async fn get_home_page(&self, browse_id: Option<&str>, params: Option<&str>) -> Result<HomePage> {
        let bid = browse_id.filter(|s| !s.is_empty()).unwrap_or("FEmusic_home");
        let resp = self.inner.browse(Some(bid), params, None, true).await?;
        Ok(parse_home_page(&resp))
    }

    pub async fn get_home_continuation(&self, continuation: &str) -> Result<HomePage> {
        let resp = self.inner.browse(None, None, Some(continuation), true).await?;
        Ok(parse_home_page(&resp))
    }

    pub async fn search_parsed(&self, query: &str, filter: Option<&str>) -> Result<ParsedSearch> {
        let params = filter_params(filter);
        let resp = self.inner.search(Some(query), params, None).await?;
        Ok(parse_search_response(&resp))
    }

    pub async fn get_album_parsed(&self, album_id: &str) -> Result<ParsedAlbum> {
        let resp = self.inner.browse(Some(album_id), None, None, true).await?;
        let mut parsed = parse_album_browse(album_id, &resp);
        if parsed.tracks.is_empty() && !parsed.audio_playlist_id.is_empty() {
            let vl = if parsed.audio_playlist_id.starts_with("VL") {
                parsed.audio_playlist_id.clone()
            } else {
                format!("VL{}", parsed.audio_playlist_id)
            };
            if let Ok(pl_resp) = self.inner.browse(Some(&vl), None, None, true).await {
                let pl = parse_playlist_browse(&vl, &pl_resp);
                parsed.tracks = pl.tracks;
                parsed.info.item.track_count = parsed.tracks.len() as i64;
                parsed.info.duration_ms = parsed.tracks.iter().map(|t| t.duration_ms).sum();
            }
        }
        Ok(parsed)
    }

    pub async fn get_artist_parsed(&self, channel_id: &str) -> Result<ParsedArtist> {
        let resp = self.inner.browse(Some(channel_id), None, None, true).await?;
        Ok(parse_artist_browse(channel_id, &resp))
    }

    pub async fn get_playlist_parsed(&self, playlist_id: &str) -> Result<ParsedPlaylist> {
        let clean = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        #[cfg(windows)]
        if let Some(saved) = self.inner.session_snapshot().await.google_session() {
            if clean == "LM" || clean.starts_with("PL") {
                return self.google.playlist(saved, clean).await;
            }
        }
        let browse_id = if clean.starts_with("FEmusic_") {
            clean.to_string()
        } else {
            format!("VL{clean}")
        };
        let resp = self.inner.browse(Some(&browse_id), None, None, true).await?;
        let mut parsed = parse_playlist_browse(clean, &resp);
        // Follow up to 4 continuation pages so large playlists load cleanly
        let mut cont = parsed.continuation.take();
        for _ in 0..4 {
            let Some(tok) = cont.take() else { break };
            match self.inner.browse(None, None, Some(&tok), true).await {
                Ok(more_resp) => {
                    let more = parse_playlist_browse(clean, &more_resp);
                    if more.tracks.is_empty() {
                        break;
                    }
                    parsed.tracks.extend(more.tracks);
                    cont = more.continuation;
                }
                Err(_) => break,
            }
        }
        parsed.item.track_count = parsed.tracks.len() as i64;
        parsed.continuation = cont;
        Ok(parsed)
    }

    pub async fn get_watch_queue(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        radio: bool,
        continuation: Option<&str>,
    ) -> Result<RadioQueuePage> {
        let effective_pl = match (playlist_id, video_id, radio) {
            (Some(pl), _, _) if !pl.is_empty() => Some(pl.to_string()),
            (_, Some(vid), true) if !vid.is_empty() => Some(format!("RDAMVM{vid}")),
            _ => None,
        };
        let resp = self
            .inner
            .next(video_id, effective_pl.as_deref(), None, continuation)
            .await?;
        Ok(parse_next_queue(&resp))
    }

    pub async fn get_lyrics_parsed(&self, video_id: &str) -> Result<Option<ParsedLyrics>> {
        let next_resp = self.inner.next(Some(video_id), None, None, None).await?;
        let Some(browse_id) = extract_lyrics_browse_id(&next_resp) else {
            return Ok(None);
        };
        // Try ANDROID_MUSIC first for synced/timed lyrics
        if let Ok(android_resp) = self
            .inner
            .browse_with_profile(ANDROID_MUSIC_LYRICS, &browse_id, false)
            .await
        {
            if let Some(parsed) = parse_lyrics_response(&android_resp) {
                if matches!(parsed, ParsedLyrics::Timed(_)) {
                    return Ok(Some(parsed));
                }
            }
        }
        // Fallback to WEB_REMIX plain lyrics
        let web_resp = self.inner.browse_with_profile(WEB_REMIX, &browse_id, true).await?;
        Ok(parse_lyrics_response(&web_resp))
    }

    pub async fn get_library_items(&self, browse_id: &str) -> Result<Vec<ParsedItem>> {
        #[cfg(windows)]
        if let Some(saved) = self.inner.session_snapshot().await.google_session() {
            return if browse_id == "FEmusic_liked_playlists" {
                self.google.playlists(saved).await
            } else {
                Ok(Vec::new())
            };
        }
        let resp = self.inner.browse(Some(browse_id), None, None, true).await?;
        Ok(collect_browse_items(&resp))
    }

    // --- Compatibility & mutation methods ------------------------------------

    pub async fn rate_song(&self, video_id: &str, rating: &str) -> Result<Value> {
        self.inner.rate_video(video_id, rating).await
    }

    pub async fn rate_playlist(&self, playlist_id: &str, rating: &str) -> Result<Value> {
        self.inner.rate_playlist(playlist_id, rating).await
    }

    pub async fn subscribe_artist(&self, channel_id: &str) -> Result<Value> {
        self.inner.subscribe(channel_id, true).await
    }

    pub async fn unsubscribe_artist(&self, channel_id: &str) -> Result<Value> {
        self.inner.subscribe(channel_id, false).await
    }

    pub async fn create_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
        video_ids: &[String],
    ) -> Result<Value> {
        self.inner.create_playlist(title, description, privacy, video_ids).await
    }

    pub async fn edit_playlist(
        &self,
        playlist_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        _privacy: Option<&str>,
    ) -> Result<Value> {
        let mut actions = Vec::new();
        if let Some(t) = title {
            actions.push(json!({ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": t }));
        }
        if let Some(d) = description {
            actions.push(json!({ "action": "ACTION_SET_PLAYLIST_DESCRIPTION", "playlistDescription": d }));
        }
        if actions.is_empty() {
            return Ok(json!({}));
        }
        self.inner.edit_playlist(playlist_id, actions).await
    }

    pub async fn delete_playlist(&self, playlist_id: &str) -> Result<Value> {
        self.inner.delete_playlist(playlist_id).await
    }

    pub async fn add_playlist_items(
        &self,
        playlist_id: &str,
        video_ids: &[String],
        _to_top: bool,
        _duplicates: bool,
    ) -> Result<Value> {
        let actions: Vec<Value> = video_ids
            .iter()
            .map(|id| json!({ "action": "ACTION_ADD_VIDEO", "addedVideoId": id }))
            .collect();
        self.inner.edit_playlist(playlist_id, actions).await
    }

    pub async fn remove_playlist_items(
        &self,
        playlist_id: &str,
        videos: &[Value],
    ) -> Result<Value> {
        let actions: Vec<Value> = videos
            .iter()
            .filter_map(|v| {
                let vid = v.get("videoId").and_then(Value::as_str)?;
                let svid = v.get("setVideoId").and_then(Value::as_str)?;
                Some(json!({
                    "action": "ACTION_REMOVE_VIDEO",
                    "removedVideoId": vid,
                    "setVideoId": svid,
                }))
            })
            .collect();
        if actions.is_empty() {
            return Ok(json!({}));
        }
        self.inner.edit_playlist(playlist_id, actions).await
    }

    pub async fn move_playlist_item(
        &self,
        playlist_id: &str,
        set_video_id: &str,
        before_set_video_id: &str,
    ) -> Result<Value> {
        let successor = if before_set_video_id.is_empty() {
            Value::Null
        } else {
            json!(before_set_video_id)
        };
        let actions = vec![json!({
            "action": "ACTION_MOVE_VIDEO_BEFORE",
            "setVideoId": set_video_id,
            "movedSetVideoIdSuccessor": successor,
        })];
        self.inner.edit_playlist(playlist_id, actions).await
    }

    /// Playback URL via native InnerTube (`VISIONOS_0_1` -> `ANDROID_KIDS` -> `IOS_PRODUCER`).
    pub async fn get_stream_url(&self, video_id: &str) -> Result<Value> {
        crate::innertube::stream_url_with(&self.inner, video_id).await
    }

    pub async fn get_video_details(&self, video_id: &str) -> Result<Value> {
        crate::innertube::video_details_with(&self.inner, video_id).await
    }

    /// Last-resort fallback: download audio via vendored yt-dlp when direct InnerTube
    /// returns UNPLAYABLE/cipher-only (e.g. age-restricted or region-locked tracks).
    pub async fn download_audio(&self, video_id: &str, output: &std::path::Path) -> Result<PathBuf> {
        let v = self
            .call_python_bridge(
                "download_audio",
                json!({"videoId": video_id, "output": output.to_string_lossy()}),
            )
            .await?;
        let path = v
            .get("file")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| output.to_path_buf());
        if path.is_file() {
            Ok(path)
        } else {
            Err(YtError::Network("yt-dlp produced no audio file".to_string()))
        }
    }

    async fn call_python_bridge(&self, method: &str, args: Value) -> Result<Value> {
        let bridge = bridge_path();
        let python = python_bin();
        let mut cmd = tokio::process::Command::new(&python);
        cmd.arg(&bridge)
            .arg("--method")
            .arg(method)
            .arg("--args")
            .arg(args.to_string());
        if let Some(h) = &self.headers {
            if h.is_file() {
                cmd.arg("--headers").arg(h);
            }
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // The app is a GUI process; without this each bridge call flashes a console window.
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let vendor = vendor_dir();
        if vendor.is_dir() {
            let sep = std::path::MAIN_SEPARATOR;
            let mut pypath = String::from(vendor.to_string_lossy());
            if let Ok(existing) = std::env::var("PYTHONPATH") {
                if !existing.is_empty() {
                    pypath.push(sep);
                    pypath.push_str(&existing);
                }
            }
            cmd.env("PYTHONPATH", pypath);
        }
        if let Some(proxy) = &self.http_proxy {
            cmd.env("HTTP_PROXY", proxy).env("HTTPS_PROXY", proxy);
        }
        let output = tokio::time::timeout(Duration::from_secs(120), cmd.output())
            .await
            .map_err(|_| YtError::Network("timed out".to_string()))?
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    YtError::PythonMissing
                } else {
                    YtError::Network(e.to_string())
                }
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let line = stdout
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        let envelope: Value = serde_json::from_str(line).map_err(|_| YtError::Decode)?;
        if envelope.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(envelope.get("data").cloned().unwrap_or(Value::Null))
        } else {
            let msg = envelope
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
                .to_string();
            Err(YtError::Remote(msg))
        }
    }

    // Legacy JSON shims used by remaining callers until migrated
    pub async fn get_new_releases(&self) -> Result<Vec<ParsedItem>> {
        self.get_library_items("FEmusic_new_releases").await
    }

    pub async fn get_podcast(&self, playlist_id: &str, _limit: u32) -> Result<ParsedPlaylist> {
        let bid = if playlist_id.starts_with("MPSP") {
            playlist_id.to_string()
        } else {
            format!("MPSP{playlist_id}")
        };
        let resp = self.inner.browse(Some(&bid), None, None, true).await?;
        Ok(parse_playlist_browse(playlist_id, &resp))
    }
}
