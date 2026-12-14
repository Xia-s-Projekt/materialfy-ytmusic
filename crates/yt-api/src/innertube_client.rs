//! Native Rust InnerTube HTTP transport modeled on Metrolist / innertubex.
//!
//! Replaces the one-shot Python `yt_bridge.py` subprocess for all YouTube Music
//! API calls (browse, search, next, account_menu, likes, playlists, lyrics, player).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use tokio::sync::RwLock;
use yt_auth::{SessionData, Store};

use crate::client::YtError;

pub const WEB_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";

#[derive(Clone, Copy, Debug)]
pub struct ClientProfile {
    pub client_name: &'static str,
    pub client_version: &'static str,
    pub client_id: &'static str,
    pub user_agent: &'static str,
    pub base_url: &'static str,
    pub origin: &'static str,
    pub referer: &'static str,
    pub os_name: Option<&'static str>,
    pub os_version: Option<&'static str>,
    pub device_make: Option<&'static str>,
    pub device_model: Option<&'static str>,
    pub android_sdk_version: Option<u32>,
    pub platform: Option<&'static str>,
    pub login_supported: bool,
    pub include_ua_in_context: bool,
}

pub const WEB_REMIX: ClientProfile = ClientProfile {
    client_name: "WEB_REMIX",
    client_version: "1.20260707.12.00",
    client_id: "67",
    user_agent: WEB_UA,
    base_url: "https://music.youtube.com/youtubei/v1",
    origin: "https://music.youtube.com",
    referer: "https://music.youtube.com/",
    os_name: None,
    os_version: None,
    device_make: None,
    device_model: None,
    android_sdk_version: None,
    platform: None,
    login_supported: true,
    include_ua_in_context: false,
};

pub const WEB: ClientProfile = ClientProfile {
    client_name: "WEB",
    client_version: "2.20260708.00.00",
    client_id: "1",
    user_agent: WEB_UA,
    base_url: "https://www.youtube.com/youtubei/v1",
    origin: "https://www.youtube.com",
    referer: "https://www.youtube.com/",
    os_name: None,
    os_version: None,
    device_make: None,
    device_model: None,
    android_sdk_version: None,
    platform: None,
    login_supported: true,
    include_ua_in_context: false,
};

pub const ANDROID_MUSIC_LYRICS: ClientProfile = ClientProfile {
    client_name: "ANDROID_MUSIC",
    client_version: "8.25.52",
    client_id: "21",
    user_agent: "com.google.android.apps.youtube.music/8.25.52 (Linux; U; Android 14) gzip",
    base_url: "https://music.youtube.com/youtubei/v1",
    origin: "https://music.youtube.com",
    referer: "https://music.youtube.com/",
    os_name: Some("Android"),
    os_version: Some("14"),
    device_make: None,
    device_model: None,
    android_sdk_version: Some(34),
    platform: None,
    login_supported: false,
    include_ua_in_context: true,
};

pub const VISIONOS_0_1: ClientProfile = ClientProfile {
    client_name: "VISIONOS",
    client_version: "0.1",
    client_id: "101",
    user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_6) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15",
    base_url: "https://music.youtube.com/youtubei/v1",
    origin: "https://music.youtube.com",
    referer: "https://music.youtube.com/",
    os_name: Some("VISION_OS"),
    os_version: Some("1.3"),
    device_make: Some("Apple"),
    device_model: Some("RealityDevice14,1"),
    android_sdk_version: None,
    platform: Some("MOBILE"),
    login_supported: false,
    include_ua_in_context: false,
};

pub const ANDROID_KIDS: ClientProfile = ClientProfile {
    client_name: "ANDROID_KIDS",
    client_version: "7.36.1",
    client_id: "18",
    user_agent: "com.google.android.apps.youtube.kids/7.36.1 (Linux; U; Android 11) gzip",
    base_url: "https://www.youtube.com/youtubei/v1",
    origin: "https://www.youtube.com",
    referer: "https://www.youtube.com/",
    os_name: Some("Android"),
    os_version: Some("11"),
    device_make: None,
    device_model: None,
    android_sdk_version: Some(30),
    platform: None,
    login_supported: false,
    include_ua_in_context: true,
};

pub const IOS_PRODUCER: ClientProfile = ClientProfile {
    client_name: "IOS_PRODUCER",
    client_version: "0.10",
    client_id: "92",
    user_agent: "com.google.ios.youtubeproducer/0.10 (iPhone16,2; U; CPU iOS 18_6_2 like Mac OS X;)",
    base_url: "https://www.youtube.com/youtubei/v1",
    origin: "https://www.youtube.com",
    referer: "https://www.youtube.com/",
    os_name: Some("iPhone"),
    os_version: Some("18.6.2.22G100"),
    device_make: Some("Apple"),
    device_model: Some("iPhone16,2"),
    android_sdk_version: None,
    platform: None,
    login_supported: false,
    include_ua_in_context: false,
};

/// Compute `SAPISIDHASH <epoch_secs>_<sha1_hex("{ts} {sapisid} {origin}")>`.
pub fn compute_sapisidhash(sapisid: &str, origin: &str) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    compute_sapisidhash_at(sapisid, origin, ts)
}

pub fn compute_sapisidhash_at(sapisid: &str, origin: &str, ts: u64) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{ts} {sapisid} {origin}").as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("SAPISIDHASH {ts}_{digest}")
}

/// Inject `PREF=hl=<hl>&gl=<gl>` into a Cookie header string (matching `innertubex`).
pub fn inject_pref_cookie(cookie: &str, hl: &str, gl: &str) -> String {
    let trimmed = cookie.trim();
    if trimmed.is_empty() {
        return format!("PREF=hl={hl}&gl={gl}");
    }
    let mut other_parts = Vec::new();
    let mut pref_extra = Vec::new();
    for part in trimmed.split(';') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some(rest) = p.strip_prefix("PREF=").or_else(|| p.strip_prefix("pref=")) {
            for kv in rest.split('&') {
                let kv = kv.trim();
                if kv.is_empty() || kv.starts_with("hl=") || kv.starts_with("gl=") {
                    continue;
                }
                pref_extra.push(kv.to_string());
            }
        } else {
            other_parts.push(p.to_string());
        }
    }
    let mut pref = format!("PREF=hl={hl}&gl={gl}");
    for kv in pref_extra {
        pref.push('&');
        pref.push_str(&kv);
    }
    other_parts.push(pref);
    other_parts.join("; ")
}

#[derive(Clone)]
pub struct InnerTubeClient {
    #[cfg(windows)]
    oauth: Arc<tokio::sync::Mutex<Option<(String, String, u64)>>>,
    http: reqwest::Client,
    session: Arc<RwLock<SessionData>>,
    store: Option<Store>,
    hl: String,
    gl: String,
}

impl InnerTubeClient {
    pub fn new(store: Option<Store>) -> Self {
        let initial = store
            .as_ref()
            .and_then(|s| s.load_session())
            .unwrap_or_default();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            #[cfg(windows)]
            oauth: Default::default(),
            http,
            session: Arc::new(RwLock::new(initial)),
            store,
            hl: "en".to_string(),
            gl: "US".to_string(),
        }
    }

    pub async fn reload_from_store(&self) {
        if let Some(store) = &self.store {
            let loaded = store.load_session().unwrap_or_default();
            *self.session.write().await = loaded;
        }
    }

    pub async fn set_session(&self, data: SessionData) {
        *self.session.write().await = data;
    }

    pub async fn clear_session(&self) {
        #[cfg(windows)]
        { *self.oauth.lock().await = None; }
        *self.session.write().await = SessionData::default();
    }

    pub async fn session_snapshot(&self) -> SessionData {
        self.session.read().await.clone()
    }

    /// Ensure we have a non-empty `visitorData` (fetches from `/sw.js_data` or `music.youtube.com` if missing).
    pub async fn ensure_visitor_data(&self) -> Option<String> {
        {
            let s = self.session.read().await;
            if !s.visitor_data.trim().is_empty() {
                return Some(s.visitor_data.clone());
            }
        }
        if let Some(vd) = self.fetch_visitor_data().await {
            {
                let mut s = self.session.write().await;
                s.visitor_data = vd.clone();
            }
            if let Some(store) = &self.store {
                store.update_visitor_data(&vd);
            }
            return Some(vd);
        }
        None
    }

    async fn fetch_visitor_data(&self) -> Option<String> {
        // Step 1: https://www.youtube.com/sw.js_data -> root[0][2][0][0][13]
        if let Ok(resp) = self
            .http
            .get("https://www.youtube.com/sw.js_data")
            .header(USER_AGENT, WEB_UA)
            .header("Accept", "application/json,text/plain,*/*")
            .header(ACCEPT_LANGUAGE, format!("{}-{},en;q=0.9", self.hl, self.gl))
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if let Ok(text) = resp.text().await {
                let body = text.split_once('\n').map(|(_, rest)| rest.trim_start()).unwrap_or(&text);
                if let Ok(v) = serde_json::from_str::<Value>(body) {
                    if let Some(vd) = v
                        .get(0)
                        .and_then(|x| x.get(2))
                        .and_then(|x| x.get(0))
                        .and_then(|x| x.get(0))
                        .and_then(|x| x.get(13))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(vd.to_string());
                    }
                }
            }
        }
        // Step 2: fallback HTML scrape from https://music.youtube.com
        if let Ok(resp) = self
            .http
            .get("https://music.youtube.com")
            .header(USER_AGENT, WEB_UA)
            .header(ACCEPT_LANGUAGE, format!("{}-{},en;q=0.9", self.hl, self.gl))
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            if let Ok(html) = resp.text().await {
                if let Ok(re) = regex::Regex::new(r#""(?:VISITOR_DATA|visitorData)"\s*:\s*"([^"]+)""#) {
                    if let Some(caps) = re.captures(&html) {
                        if let Some(m) = caps.get(1) {
                            if !m.as_str().is_empty() {
                                return Some(m.as_str().to_string());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn build_context(&self, profile: ClientProfile, session: &SessionData, set_login: bool) -> Value {
        let mut client = serde_json::Map::new();
        client.insert("clientName".into(), json!(profile.client_name));
        client.insert("clientVersion".into(), json!(profile.client_version));
        if profile.include_ua_in_context {
            client.insert("userAgent".into(), json!(profile.user_agent));
        }
        if let Some(v) = profile.os_name {
            client.insert("osName".into(), json!(v));
        }
        if let Some(v) = profile.os_version {
            client.insert("osVersion".into(), json!(v));
        }
        if let Some(v) = profile.device_make {
            client.insert("deviceMake".into(), json!(v));
        }
        if let Some(v) = profile.device_model {
            client.insert("deviceModel".into(), json!(v));
        }
        if let Some(v) = profile.android_sdk_version {
            client.insert("androidSdkVersion".into(), json!(v));
        }
        if let Some(v) = profile.platform {
            client.insert("platform".into(), json!(v));
        }
        if !self.gl.is_empty() {
            client.insert("gl".into(), json!(self.gl));
        }
        if !self.hl.is_empty() {
            client.insert("hl".into(), json!(self.hl));
        }
        if !session.visitor_data.trim().is_empty() {
            client.insert("visitorData".into(), json!(session.visitor_data.trim()));
        }

        let mut user = serde_json::Map::new();
        user.insert("lockedSafetyMode".into(), json!(false));
        if set_login && profile.login_supported {
            if let Some(dsid) = session.effective_data_sync_id() {
                user.insert("onBehalfOfUser".into(), json!(dsid));
            }
        }

        json!({
            "client": Value::Object(client),
            "request": {
                "internalExperimentFlags": [],
                "useSsl": true,
            },
            "user": Value::Object(user),
        })
    }

    #[cfg(all(test, windows))]
    async fn mock_menu(&self, base_url: &'static str) -> Result<(u16, Value), YtError> {
        self.post_inner(ClientProfile { base_url, ..WEB_REMIX }, "account/account_menu",
            None, serde_json::Map::new(), true, false).await
    }

    async fn post_inner(
        &self,
        profile: ClientProfile,
        endpoint: &str,
        extra_query: Option<&str>,
        mut body: serde_json::Map<String, Value>,
        set_login: bool,
        retry_transient: bool,
    ) -> Result<(u16, Value), YtError> {
        let session = self.session.read().await.clone();
        body.insert("context".into(), self.build_context(profile, &session, set_login));
        let payload = Value::Object(body);

        let url = match extra_query {
            Some(q) if !q.is_empty() => format!("{}/{endpoint}?prettyPrint=false&{q}", profile.base_url),
            _ => format!("{}/{endpoint}?prettyPrint=false", profile.base_url),
        };

        let max_attempts = if retry_transient { 3 } else { 1 };
        let mut delay = Duration::from_millis(500);

        for attempt in 1..=max_attempts {
            let mut req = self
                .http
                .post(&url)
                .header(CONTENT_TYPE, "application/json")
                .header(USER_AGENT, profile.user_agent)
                .header("X-Goog-Api-Format-Version", "1")
                .header("X-YouTube-Client-Name", profile.client_id)
                .header("X-YouTube-Client-Version", profile.client_version)
                .header(ORIGIN, profile.origin)
                .header("X-Origin", profile.origin)
                .header(REFERER, profile.referer)
                .header(ACCEPT_LANGUAGE, format!("{}-{},en;q=0.9", self.hl, self.gl));

            let vd = session.visitor_data.trim();
            if !vd.is_empty() && vd.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                req = req.header("X-Goog-Visitor-Id", vd);
            }

            #[cfg(windows)]
            if let Some(saved) = session.google_session().filter(|_| profile.login_supported && set_login) {
                let mut cache = self.oauth.lock().await;
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default().as_secs();
                if !matches!(cache.as_ref(), Some((key, _, expires)) if key == saved && *expires > now + 60) {
                    let (token, expires) = yt_auth::webview_login::access_token(saved).await
                        .map_err(|_| YtError::NotSignedIn)?;
                    *cache = Some((saved.to_owned(), token, expires));
                }
                if let Some((_, token, _)) = cache.as_ref() {
                    req = req.bearer_auth(token);
                }
            }
            if profile.login_supported && set_login && !session.cookie.trim().is_empty() {
                let cookie_hdr = inject_pref_cookie(&session.cookie, &self.hl, &self.gl);
                req = req
                    .header(COOKIE, cookie_hdr)
                    .header("X-Goog-AuthUser", session.effective_auth_user());
                if let Some(sapisid) = session.sapisid() {
                    req = req.header(AUTHORIZATION, compute_sapisidhash(&sapisid, profile.origin));
                }
            }

            match req.json(&payload).send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let is_transient = matches!(status, 408 | 425 | 500 | 502 | 503 | 504);
                    if is_transient && attempt < max_attempts {
                        tokio::time::sleep(delay).await;
                        delay *= 2;
                        continue;
                    }
                    let text = resp
                        .text()
                        .await
                        .map_err(|e| YtError::Network(e.to_string()))?;
                    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                    if status == 401 || status == 403 {
                        return Ok((status, parsed));
                    }
                    if !(200..300).contains(&status) {
                        let msg = parsed
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or(&text);
                        return Err(YtError::Remote(format!("HTTP {status}: {msg}")));
                    }
                    return Ok((status, parsed));
                }
                Err(e) => {
                    if attempt < max_attempts {
                        tokio::time::sleep(delay).await;
                        delay *= 2;
                        continue;
                    }
                    return Err(YtError::Network(e.to_string()));
                }
            }
        }
        Err(YtError::Network("request failed".to_string()))
    }

    pub async fn browse(
        &self,
        browse_id: Option<&str>,
        params: Option<&str>,
        continuation: Option<&str>,
        set_login: bool,
    ) -> Result<Value, YtError> {
        let mut body = serde_json::Map::new();
        if let Some(id) = browse_id.filter(|s| !s.is_empty()) {
            body.insert("browseId".into(), json!(id));
        }
        if let Some(p) = params.filter(|s| !s.is_empty()) {
            body.insert("params".into(), json!(p));
        }
        if let Some(c) = continuation.filter(|s| !s.is_empty()) {
            body.insert("continuation".into(), json!(c));
        }
        let (status, val) = self
            .post_inner(WEB_REMIX, "browse", None, body, set_login, true)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn browse_with_profile(
        &self,
        profile: ClientProfile,
        browse_id: &str,
        set_login: bool,
    ) -> Result<Value, YtError> {
        let mut body = serde_json::Map::new();
        body.insert("browseId".into(), json!(browse_id));
        let (status, val) = self
            .post_inner(profile, "browse", None, body, set_login, true)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn next(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        params: Option<&str>,
        continuation: Option<&str>,
    ) -> Result<Value, YtError> {
        let mut body = serde_json::Map::new();
        if let Some(v) = video_id.filter(|s| !s.is_empty()) {
            body.insert("videoId".into(), json!(v));
        }
        if let Some(p) = playlist_id.filter(|s| !s.is_empty()) {
            body.insert("playlistId".into(), json!(p));
        }
        if let Some(p) = params.filter(|s| !s.is_empty()) {
            body.insert("params".into(), json!(p));
        }
        if let Some(c) = continuation.filter(|s| !s.is_empty()) {
            body.insert("continuation".into(), json!(c));
        }
        body.insert("contentCheckOk".into(), json!(true));
        body.insert("racyCheckOk".into(), json!(true));
        let (status, val) = self
            .post_inner(WEB_REMIX, "next", None, body, true, true)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn search(
        &self,
        query: Option<&str>,
        params: Option<&str>,
        continuation: Option<&str>,
    ) -> Result<Value, YtError> {
        let mut body = serde_json::Map::new();
        let extra_query = if let Some(tok) = continuation.filter(|s| !s.is_empty()) {
            let enc = urlencoding::encode(tok);
            Some(format!("continuation={enc}&ctoken={enc}"))
        } else {
            if let Some(q) = query {
                body.insert("query".into(), json!(q));
            }
            if let Some(p) = params.filter(|s| !s.is_empty()) {
                body.insert("params".into(), json!(p));
            }
            None
        };
        let (status, val) = self
            .post_inner(WEB_REMIX, "search", extra_query.as_deref(), body, true, true)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn account_menu(&self) -> Result<(u16, Value), YtError> {
        self.post_inner(WEB_REMIX, "account/account_menu", None, serde_json::Map::new(), true, true)
            .await
    }

    pub async fn rate_video(&self, video_id: &str, rating: &str) -> Result<Value, YtError> {
        let endpoint = match rating.to_ascii_uppercase().as_str() {
            "LIKE" => "like/like",
            "DISLIKE" => "like/dislike",
            _ => "like/removelike",
        };
        let mut body = serde_json::Map::new();
        body.insert("target".into(), json!({ "videoId": video_id }));
        let (status, val) = self.post_inner(WEB_REMIX, endpoint, None, body, true, false).await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn rate_playlist(&self, playlist_id: &str, rating: &str) -> Result<Value, YtError> {
        let endpoint = match rating.to_ascii_uppercase().as_str() {
            "LIKE" => "like/like",
            _ => "like/removelike",
        };
        let clean_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let mut body = serde_json::Map::new();
        body.insert("target".into(), json!({ "playlistId": clean_id }));
        let (status, val) = self.post_inner(WEB_REMIX, endpoint, None, body, true, false).await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn subscribe(&self, channel_id: &str, subscribe: bool) -> Result<Value, YtError> {
        let endpoint = if subscribe {
            "subscription/subscribe"
        } else {
            "subscription/unsubscribe"
        };
        let mut body = serde_json::Map::new();
        body.insert("channelIds".into(), json!([channel_id]));
        let (status, val) = self.post_inner(WEB_REMIX, endpoint, None, body, true, false).await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn create_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
        video_ids: &[String],
    ) -> Result<Value, YtError> {
        let mut body = serde_json::Map::new();
        body.insert("title".into(), json!(title));
        if !description.is_empty() {
            body.insert("description".into(), json!(description));
        }
        body.insert("privacyStatus".into(), json!(privacy));
        if !video_ids.is_empty() {
            body.insert("videoIds".into(), json!(video_ids));
        }
        let (status, val) = self
            .post_inner(WEB_REMIX, "playlist/create", None, body, true, false)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn delete_playlist(&self, playlist_id: &str) -> Result<Value, YtError> {
        let clean_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let mut body = serde_json::Map::new();
        body.insert("playlistId".into(), json!(clean_id));
        let (status, val) = self
            .post_inner(WEB_REMIX, "playlist/delete", None, body, true, false)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn edit_playlist(&self, playlist_id: &str, actions: Vec<Value>) -> Result<Value, YtError> {
        let clean_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let mut body = serde_json::Map::new();
        body.insert("playlistId".into(), json!(clean_id));
        body.insert("actions".into(), Value::Array(actions));
        let (status, val) = self
            .post_inner(WEB_REMIX, "browse/edit_playlist", None, body, true, false)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }

    pub async fn player(&self, profile: ClientProfile, video_id: &str) -> Result<Value, YtError> {
        let _ = self.ensure_visitor_data().await;
        let mut body = serde_json::Map::new();
        body.insert("videoId".into(), json!(video_id));
        body.insert("contentCheckOk".into(), json!(true));
        body.insert("racyCheckOk".into(), json!(true));
        let (status, val) = self
            .post_inner(profile, "player", None, body, profile.login_supported, true)
            .await?;
        if status == 401 || status == 403 {
            return Err(YtError::NotSignedIn);
        }
        Ok(val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sapisidhash_matches_spec() {
        let h = compute_sapisidhash_at("my_sapisid", "https://music.youtube.com", 1700000000);
        assert!(h.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(h.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn oauth_menu_uses_bearer_without_cookie() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Box::leak(format!("http://{}", listener.local_addr().unwrap()).into_boxed_str());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let headers: Vec<_> = BufReader::new(&stream).lines().map(Result::unwrap)
                .take_while(|s| !s.is_empty()).collect();
            assert!(headers.iter().any(|s| s.eq_ignore_ascii_case("authorization: Bearer mock-access")));
            assert!(!headers.iter().any(|s| s.to_lowercase().starts_with("cookie:")));
            let body = r#"{"activeAccountHeaderRenderer":{"accountName":{"runs":[{"text":"Test"}]}}}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        });
        let mut client = InnerTubeClient::new(None);
        client.http = reqwest::Client::builder().no_proxy().build().unwrap();
        client.set_session(SessionData { authorization: "DPAPI-OAuth mock".into(), ..Default::default() }).await;
        *client.oauth.lock().await = Some(("mock".into(), "mock-access".into(), u64::MAX));
        let (status, body) = client.mock_menu(base).await.unwrap();
        server.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(crate::parsers::account::parse_account_menu(&body).unwrap().name, "Test");
    }

    #[test]
    fn pref_cookie_injection_preserves_other_cookies() {
        let out = inject_pref_cookie("SID=1; PREF=tz=Asia.Jakarta&hl=id&f6=400; SAPISID=abc", "en", "US");
        assert!(out.contains("SID=1"));
        assert!(out.contains("SAPISID=abc"));
        assert!(out.contains("PREF=hl=en&gl=US&tz=Asia.Jakarta&f6=400"));
    }
}
