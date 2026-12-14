//! Session & headers-auth JSON persistence.
//! File lives at `<state>/ytmusic/headers.json` with `0600` on unix.
//! Backwards-compatible with legacy `{"cookie","authorization","origin"}` files
//! while also persisting `visitor_data`, `data_sync_id`, `auth_user`, and
//! `cached_account` so reboots never lose the signed-in session.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedAccount {
    pub channel_id: String,
    pub name: String,
    pub email: String,
    pub avatar: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionData {
    pub cookie: String,
    pub authorization: String,
    pub origin: String,
    pub visitor_data: String,
    pub data_sync_id: String,
    pub auth_user: String,
    pub cached_account: Option<SavedAccount>,
}

impl SessionData {
    #[cfg(windows)]
    pub fn google_session(&self) -> Option<&str> {
        self.authorization.strip_prefix("DPAPI-OAuth ").filter(|s| !s.is_empty() && self.cookie.is_empty())
    }

    pub fn sapisid(&self) -> Option<String> {
        extract_sapisid(&self.cookie)
    }

    pub fn has_auth(&self) -> bool {
        #[cfg(windows)]
        if self.google_session().is_some() {
            return true;
        }
        !self.cookie.trim().is_empty() && self.sapisid().is_some()
    }

    pub fn effective_auth_user(&self) -> &str {
        let trimmed = self.auth_user.trim();
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            trimmed
        } else {
            "0"
        }
    }

    pub fn effective_data_sync_id(&self) -> Option<String> {
        let s = sanitize_data_sync_id(&self.data_sync_id);
        (!s.is_empty()).then_some(s)
    }
}

/// Strip control characters and optional leading `Cookie:` prefix.
pub fn sanitize_cookie_string(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !matches!(c, '\r' | '\n' | '\t') && !c.is_control())
        .collect();
    let trimmed = cleaned.trim();
    trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Parse a `Cookie` header into a map (later entries overwrite earlier ones).
pub fn parse_cookie_map(cookie: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let sanitized = sanitize_cookie_string(cookie);
    for part in sanitized.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((k, v)) = part.split_once('=') {
            let k = k
                .trim()
                .strip_prefix("Cookie:")
                .or_else(|| k.trim().strip_prefix("cookie:"))
                .unwrap_or(k.trim())
                .trim();
            let v = v.trim();
            if !k.is_empty() {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

/// Extract SAPISID credential in Metrolist priority order:
/// `SAPISID` -> `__Secure-3PAPISID` -> `__Secure-1PAPISID`.
pub fn extract_sapisid(cookie: &str) -> Option<String> {
    let map = parse_cookie_map(cookie);
    for key in ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"] {
        if let Some(val) = map.get(key) {
            if !val.trim().is_empty() {
                return Some(val.trim().to_string());
            }
        }
    }
    None
}

/// Normalize Google `DATASYNC_ID` (`"<effective>||<owner>"` -> `"<effective>"`).
pub fn sanitize_data_sync_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let before = trimmed.split("||").next().unwrap_or("");
    if !before.trim().is_empty() {
        before.trim().to_string()
    } else {
        trimmed
            .split_once("||")
            .map(|(_, after)| after.trim())
            .unwrap_or("")
            .to_string()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeadersAuth {
    /// Normalized headers-auth / session JSON.
    pub json: String,
}

impl HeadersAuth {
    fn session_json(session: &SessionData) -> String {
        serde_json::to_string(session).unwrap_or_default()
    }

    fn browser_session(
        cookie: String,
        authorization: Option<String>,
        visitor_data: Option<String>,
        data_sync_id: Option<String>,
        auth_user: Option<String>,
    ) -> SessionData {
        SessionData {
            cookie: sanitize_cookie_string(&cookie),
            authorization: authorization.unwrap_or_else(|| "SAPISIDHASH placeholder".to_string()),
            origin: "https://music.youtube.com".to_string(),
            visitor_data: visitor_data.unwrap_or_default().trim().to_string(),
            data_sync_id: sanitize_data_sync_id(data_sync_id.as_deref().unwrap_or("")),
            auth_user: auth_user
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or("0")
                .to_string(),
            cached_account: None,
        }
    }

    /// Parse pasted credentials in any supported format:
    /// 1. JSON object (`headers_auth` or `SessionData`)
    /// 2. Cookie-Editor JSON array (`[{"name":...,"value":...}]`)
    /// 3. Metrolist token export (`***INNERTUBE COOKIE*** =...`)
    /// 4. Raw `Cookie: a=1; b=2` header string
    pub fn normalize(pasted: &str) -> anyhow::Result<String> {
        let session = Self::parse_session(pasted)?;
        Ok(Self::session_json(&session))
    }

    pub fn parse_session(pasted: &str) -> anyhow::Result<SessionData> {
        let trimmed = pasted.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Nothing to save.");
        }
        // Metrolist token block format
        if trimmed.contains("***INNERTUBE COOKIE***") {
            return Self::parse_metrolist_tokens(trimmed);
        }
        if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
            return Self::normalize_cookie_string(trimmed.to_string());
        }
        let v: serde_json::Value = serde_json::from_str(trimmed).map_err(|_| {
            anyhow::anyhow!(
                "Not valid JSON. Paste a headers-auth JSON object, a Cookie-Editor JSON array, Metrolist token block, or a raw Cookie header string."
            )
        })?;
        match &v {
            serde_json::Value::Object(o) => {
                let get_str = |keys: &[&str]| -> Option<String> {
                    keys.iter()
                        .find_map(|k| o.get(*k).and_then(|v| v.as_str()))
                        .map(|s| s.to_string())
                };
                let cookie = get_str(&["cookie", "Cookie"]);
                let authorization = get_str(&["authorization", "Authorization"]);
                if cookie.is_none() && authorization.is_none() {
                    anyhow::bail!(
                        "Not a YouTube Music headers file — expected JSON with \"cookie\" or \"authorization\"."
                    );
                }
                let visitor_data = get_str(&["visitor_data", "visitorData", "x-goog-visitor-id", "X-Goog-Visitor-Id"]);
                let data_sync_id = get_str(&["data_sync_id", "dataSyncId"]);
                let auth_user = get_str(&["auth_user", "authUser", "x-goog-authuser", "X-Goog-AuthUser"]);
                let mut session = Self::browser_session(
                    cookie.unwrap_or_default(),
                    authorization,
                    visitor_data,
                    data_sync_id,
                    auth_user,
                );
                if let Some(cached) = o.get("cached_account") {
                    session.cached_account = serde_json::from_value(cached.clone()).ok();
                }
                Ok(session)
            }
            serde_json::Value::Array(items) => {
                let mut cookie = String::new();
                for item in items {
                    let (Some(name), Some(value)) = (
                        item.get("name").and_then(|n| n.as_str()),
                        item.get("value").and_then(|v| v.as_str()),
                    ) else {
                        anyhow::bail!("Cookie export entries must have \"name\" and \"value\" string fields.");
                    };
                    if !name.is_empty() {
                        if !cookie.is_empty() {
                            cookie.push_str("; ");
                        }
                        cookie.push_str(name);
                        cookie.push('=');
                        cookie.push_str(value);
                    }
                }
                if extract_sapisid(&cookie).is_some() {
                    Ok(Self::browser_session(cookie, None, None, None, None))
                } else if cookie.is_empty() {
                    anyhow::bail!("Cookie export is empty.");
                } else {
                    anyhow::bail!(
                        "Cookie export does not contain SAPISID / __Secure-3PAPISID — export cookies for music.youtube.com."
                    );
                }
            }
            _ => anyhow::bail!("Expected a headers-auth JSON object or a cookie export array."),
        }
    }

    fn parse_metrolist_tokens(raw: &str) -> anyhow::Result<SessionData> {
        let mut cookie = String::new();
        let mut visitor_data = String::new();
        let mut data_sync_id = String::new();
        let mut auth_user = String::new();
        for line in raw.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("***INNERTUBE COOKIE***") {
                cookie = rest.trim_start_matches([' ', '=']).trim().to_string();
            } else if let Some(rest) = line.strip_prefix("***VISITOR DATA***") {
                visitor_data = rest.trim_start_matches([' ', '=']).trim().to_string();
            } else if let Some(rest) = line.strip_prefix("***DATASYNC ID***") {
                data_sync_id = rest.trim_start_matches([' ', '=']).trim().to_string();
            } else if let Some(rest) = line.strip_prefix("***AUTH USER***") {
                auth_user = rest.trim_start_matches([' ', '=']).trim().to_string();
            }
        }
        if extract_sapisid(&cookie).is_none() {
            anyhow::bail!("Token block does not contain a valid YouTube cookie (SAPISID / __Secure-3PAPISID).");
        }
        Ok(Self::browser_session(
            cookie,
            None,
            Some(visitor_data),
            Some(data_sync_id),
            Some(auth_user),
        ))
    }

    fn normalize_cookie_string(raw: String) -> anyhow::Result<SessionData> {
        let without_prefix = sanitize_cookie_string(&raw);
        let mut pairs: Vec<String> = Vec::new();
        for part in without_prefix.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            match part.split_once('=') {
                Some((name, _value)) if !name.trim().is_empty() => pairs.push(part.to_string()),
                _ => anyhow::bail!(
                    "Not a valid Cookie header — expected `name=value; ...` pairs (or paste headers-auth JSON / cookie export)."
                ),
            }
        }
        let cookie = pairs.join("; ");
        if extract_sapisid(&cookie).is_some() {
            Ok(Self::browser_session(cookie, None, None, None, None))
        } else if cookie.is_empty() {
            anyhow::bail!("Nothing to save.");
        } else {
            anyhow::bail!(
                "Cookie string does not contain SAPISID / __Secure-3PAPISID — copy the full Cookie header from music.youtube.com."
            );
        }
    }

    pub fn is_valid(&self) -> bool {
        Self::parse_session(&self.json).is_ok()
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn file_path(&self) -> PathBuf {
        self.dir.join("ytmusic").join("headers.json")
    }

    pub fn load(&self) -> Option<HeadersAuth> {
        let json = std::fs::read_to_string(self.file_path()).ok()?;
        let auth = HeadersAuth { json };
        auth.is_valid().then_some(auth)
    }

    pub fn load_session(&self) -> Option<SessionData> {
        let json = std::fs::read_to_string(self.file_path()).ok()?;
        #[cfg(windows)]
        if let Ok(session) = serde_json::from_str::<SessionData>(&json) {
            if session.google_session().is_some() {
                return Some(session);
            }
        }
        HeadersAuth::parse_session(&json).ok()
    }

    pub fn save(&self, json: &str) -> anyhow::Result<()> {
        let session = HeadersAuth::parse_session(json)?;
        self.save_session(&session)
    }

    pub fn save_session(&self, session: &SessionData) -> anyhow::Result<()> {
        let serialized = serde_json::to_string(session)?;
        let path = self.file_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, serialized.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn update_cached_account(&self, account: SavedAccount) {
        if let Some(mut session) = self.load_session() {
            if session.cached_account.as_ref() != Some(&account) {
                session.cached_account = Some(account);
                let _ = self.save_session(&session);
            }
        }
    }

    pub fn update_visitor_data(&self, visitor_data: &str) {
        let vd = visitor_data.trim();
        if vd.is_empty() {
            return;
        }
        if let Some(mut session) = self.load_session() {
            if session.visitor_data != vd {
                session.visitor_data = vd.to_string();
                let _ = self.save_session(&session);
            }
        }
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(self.file_path());
    }

    pub fn has_auth(&self) -> bool {
        #[cfg(windows)]
        if self.load_session().is_some_and(|s| s.google_session().is_some()) {
            return true;
        }
        self.load().is_some()
    }
}

fn write_private(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.flush()
}
