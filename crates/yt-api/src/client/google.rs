//! Windows desktop grants are only sent to the supported YouTube Data API.
use super::{AccountProfile, ParsedItem, ParsedPlaylist, Result, SessionCheck, Value, YtError};
use md3_model::{PlaylistItem, TrackItem};
use std::{sync::Arc, time::{Duration, SystemTime, UNIX_EPOCH}};
use tokio::sync::Mutex;

#[derive(Clone, Default)]
pub(super) struct DataApi {
    token: Arc<Mutex<Option<(String, String, u64)>>>,
    #[cfg(test)]
    mock_url: Option<String>,
}

fn text(v: &Value, path: &str) -> String {
    v.pointer(path).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn cover(v: &Value) -> String {
    text(v, "/snippet/thumbnails/medium/url")
}

fn playlist_item(v: &Value) -> PlaylistItem {
    let id = text(v, "/id");
    PlaylistItem {
        uri: format!("ytmusic:playlist:{id}"), playlist_id: id,
        title: text(v, "/snippet/title"), cover: cover(v),
        owner: text(v, "/snippet/channelTitle"),
        track_count: v["contentDetails"]["itemCount"].as_i64().unwrap_or_default(),
        ..Default::default()
    }
}

impl DataApi {
    pub async fn clear(&self) {
        *self.token.lock().await = None;
    }

    async fn bearer(&self, saved: &str) -> Result<String> {
        let mut cache = self.token.lock().await;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        if let Some((key, token, expiry)) = cache.as_ref() {
            if key == saved && *expiry > now + 60 {
                return Ok(token.clone());
            }
        }
        let (token, expiry) = yt_auth::webview_login::access_token(saved).await
            .map_err(|_| YtError::NotSignedIn)?;
        *cache = Some((saved.into(), token.clone(), expiry));
        Ok(token)
    }

    async fn list(&self, saved: &str, endpoint: &str, filter: (&str, &str)) -> Result<Vec<Value>> {
        let root = "https://www.googleapis.com/youtube/v3";
        #[cfg(test)]
        let root = self.mock_url.as_deref().unwrap_or(root);
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(25)).build().map_err(|e| YtError::Network(e.to_string()))?;
        let mut items = Vec::new();
        let mut page = String::new();
        for _ in 0..5 {
            let mut req = http.get(format!("{root}/{endpoint}"))
                .bearer_auth(self.bearer(saved).await?)
                .query(&[("part", "snippet,contentDetails"), ("maxResults", "50"), filter]);
            if !page.is_empty() {
                req = req.query(&[("pageToken", &page)]);
            }
            let response = req.send().await.map_err(|e| YtError::Network(e.to_string()))?;
            if response.status().as_u16() == 401 {
                self.clear().await;
                return Err(YtError::NotSignedIn);
            }
            if !response.status().is_success() {
                return Err(YtError::Remote(format!("YouTube Data API: {}", response.status())));
            }
            let body: Value = response.json().await.map_err(|_| YtError::Decode)?;
            items.extend(body["items"].as_array().ok_or(YtError::Decode)?.iter().cloned());
            page = text(&body, "/nextPageToken");
            if page.is_empty() { break; }
        }
        Ok(items)
    }

    pub async fn account(&self, saved: &str) -> Result<SessionCheck> {
        let channels = self.list(saved, "channels", ("mine", "true")).await?;
        let channel = channels.first().ok_or_else(|| YtError::Remote("No YouTube channel found.".into()))?;
        let name = text(channel, "/snippet/title");
        let handle = text(channel, "/id");
        if name.is_empty() || handle.is_empty() { return Err(YtError::Decode); }
        Ok(SessionCheck::SignedIn(AccountProfile {
            name, handle, avatar: cover(channel), ..Default::default()
        }))
    }

    pub async fn playlists(&self, saved: &str) -> Result<Vec<ParsedItem>> {
        Ok(self.list(saved, "playlists", ("mine", "true")).await?.iter()
            .map(|v| ParsedItem::Playlist(playlist_item(v), String::new())).collect())
    }

    pub async fn playlist(&self, saved: &str, id: &str) -> Result<ParsedPlaylist> {
        let (item, videos) = if id == "LM" {
            (PlaylistItem { playlist_id: "LM".into(), title: "Liked videos".into(), ..Default::default() },
             self.list(saved, "videos", ("myRating", "like")).await?)
        } else {
            let metadata = self.list(saved, "playlists", ("id", id)).await?;
            (playlist_item(metadata.first().ok_or(YtError::Decode)?),
             self.list(saved, "playlistItems", ("playlistId", id)).await?)
        };
        let tracks = videos.iter().filter_map(|v| {
            let video = text(v, if id == "LM" { "/id" } else { "/contentDetails/videoId" });
            if video.is_empty() { return None; }
            Some(TrackItem {
                uri: format!("ytmusic:track:{video}"), track_id: video,
                title: text(v, "/snippet/title"), available: true, cover: cover(v),
                artists: text(v, if id == "LM" { "/snippet/channelTitle" } else { "/snippet/videoOwnerChannelTitle" }),
                ..Default::default()
            })
        }).collect();
        Ok(ParsedPlaylist { item, tracks, continuation: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[tokio::test]
    async fn restored_native_session_loads_private_library() {
        let dir = std::env::temp_dir().join(format!("materialfy-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let store = yt_auth::Store::new(dir.clone());
        store.save_session(&yt_auth::SessionData {
            authorization: "DPAPI-OAuth fixture".into(), ..Default::default()
        }).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = crate::YtClient::with_store(store.clone());
        client.google.mock_url = Some(format!("http://{}", listener.local_addr().unwrap()));
        *client.google.token.lock().await = Some(("fixture".into(), "test-access".into(), u64::MAX));
        let server = std::thread::spawn(move || {
            for (endpoint, filter, id) in [
                ("channels", "mine=true", "UC1"), ("playlists", "mine=true", "PL1"),
                ("videos", "myRating=like", "video1")
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let headers: Vec<_> = BufReader::new(&stream).lines().map(|l| l.unwrap())
                    .take_while(|s| !s.is_empty()).collect();
                assert!(headers[0].starts_with(&format!("GET /{endpoint}?")));
                assert!(headers[0].contains(filter));
                assert!(headers.iter().any(|s| s.eq_ignore_ascii_case("authorization: Bearer test-access")));
                let body = serde_json::json!({"items":[{"id":id,"snippet":{"title":"Private"}}]}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        assert!(matches!(client.verify_session().await.unwrap(), SessionCheck::SignedIn(p) if p.handle == "UC1"));
        let playlists = client.get_library_items("FEmusic_liked_playlists").await.unwrap();
        assert!(matches!(&playlists[0], ParsedItem::Playlist(p, _) if p.playlist_id == "PL1"));
        assert_eq!(client.get_playlist_parsed("LM").await.unwrap().tracks[0].track_id, "video1");
        server.join().unwrap();
        store.clear();
        assert!(!store.has_auth());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
