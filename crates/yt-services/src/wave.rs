//! Radio ("Wave") service via native InnerTube `next` (`RDAMVM*` / artist / album / playlist radio).

use std::sync::Arc;

use md3_model::{PlayContext, RadioSeed, RadioSeedGroup, TrackItem, contexts};
use tokio::runtime::Handle;
use tokio::sync::watch;

use mf_platform::SettingsStore;
use yt_player::PlayerHandle;

use crate::auth::AuthService;
use crate::history::HistoryService;
use crate::library::LibraryService;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaveSnapshot {
    pub active: bool,
    pub loading: bool,
    pub station_title: String,
    pub station_uri: String,
    pub selected: String,
    pub tracks: Arc<Vec<TrackItem>>,
    pub seeds: Arc<Vec<RadioSeedGroup>>,
    pub locked: bool,
    pub error_text: String,
}

pub struct WaveService {
    rt: Handle,
    auth: Arc<AuthService>,
    player: PlayerHandle,
    library: Arc<LibraryService>,
    history: Arc<HistoryService>,
    _settings: Arc<SettingsStore>,
    snapshot: watch::Sender<WaveSnapshot>,
}

impl WaveService {
    pub fn new(
        rt: Handle,
        auth: Arc<AuthService>,
        player: PlayerHandle,
        library: Arc<LibraryService>,
        history: Arc<HistoryService>,
        settings: Arc<SettingsStore>,
    ) -> Arc<Self> {
        let (snapshot, _) = watch::channel(WaveSnapshot::default());
        let svc = Arc::new(Self {
            rt: rt.clone(),
            auth,
            player,
            library: library.clone(),
            history: history.clone(),
            _settings: settings,
            snapshot,
        });
        svc.rebuild_seeds();

        let s2 = svc.clone();
        let mut lib_rx = library.subscribe();
        let mut hist_rx = history.subscribe();
        rt.spawn(async move {
            loop {
                tokio::select! {
                    ev = lib_rx.recv() => match ev {
                        Ok(_) => s2.rebuild_seeds(),
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        Err(_) => {}
                    },
                    ev = hist_rx.recv() => match ev {
                        Ok(_) => s2.rebuild_seeds(),
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        Err(_) => {}
                    },
                }
            }
        });
        svc
    }

    fn rebuild_seeds(&self) {
        let mut groups = Vec::new();
        let recent_items: Vec<RadioSeed> = self
            .history
            .recent(12)
            .into_iter()
            .filter(|r| !r.track.track_id.is_empty())
            .take(8)
            .map(|r| RadioSeed {
                uri: r.track.play_uri(),
                label: r.track.title,
                cover: r.track.cover,
                kind: "track".into(),
            })
            .collect();
        if !recent_items.is_empty() {
            groups.push(RadioSeedGroup {
                key: "recent".into(),
                title: "Recent tracks".into(),
                items: recent_items,
            });
        }
        let artist_items: Vec<RadioSeed> = self
            .library
            .artists()
            .into_iter()
            .take(8)
            .map(|a| RadioSeed {
                uri: a.uri,
                label: a.name,
                cover: a.cover,
                kind: "artist".into(),
            })
            .collect();
        if !artist_items.is_empty() {
            groups.push(RadioSeedGroup {
                key: "artists".into(),
                title: "Your artists".into(),
                items: artist_items,
            });
        }
        let pl_items: Vec<RadioSeed> = self
            .library
            .playlists()
            .into_iter()
            .take(8)
            .map(|p| RadioSeed {
                uri: p.uri,
                label: p.title,
                cover: p.cover,
                kind: "playlist".into(),
            })
            .collect();
        if !pl_items.is_empty() {
            groups.push(RadioSeedGroup {
                key: "collections".into(),
                title: "Albums & playlists".into(),
                items: pl_items,
            });
        }
        let first_uri = groups
            .first()
            .and_then(|g| g.items.first())
            .map(|s| s.uri.clone())
            .unwrap_or_default();
        self.snapshot.send_modify(|s| {
            s.seeds = Arc::new(groups);
            if s.selected.is_empty() && !first_uri.is_empty() {
                s.selected = first_uri;
            }
        });
    }

    pub fn play(&self) {
        let sel = self.snapshot.borrow().selected.clone();
        if !sel.is_empty() {
            self.play_station(sel, String::new());
        }
    }

    pub fn play_station(&self, seed_uri: String, title: String) {
        let api = self.auth.api();
        let player = self.player.clone();
        let snapshot = self.snapshot.clone();
        let kind = yt_api::util::uri_kind(&seed_uri).unwrap_or("track");
        let id = seed_uri.rsplit(':').next().unwrap_or(&seed_uri).to_string();
        if id.is_empty() {
            return;
        }
        self.rt.spawn(async move {
            snapshot.send_modify(|s| {
                s.loading = true;
                s.selected = seed_uri.clone();
                s.error_text.clear();
            });
            let result = match kind {
                "playlist" => {
                    let clean = id.strip_prefix("VL").unwrap_or(&id);
                    api.get_watch_queue(None, Some(&format!("RDAMPL{clean}")), true, None)
                        .await
                }
                "album" => match api.get_album_parsed(&id).await {
                    Ok(alb) if !alb.audio_playlist_id.is_empty() => {
                        api.get_watch_queue(None, Some(&format!("RDAMPL{}", alb.audio_playlist_id)), true, None)
                            .await
                    }
                    Ok(alb) if !alb.tracks.is_empty() => {
                        api.get_watch_queue(Some(&alb.tracks[0].track_id), None, true, None)
                            .await
                    }
                    Ok(_) => Err(yt_api::YtError::Remote("Empty album".into())),
                    Err(e) => Err(e),
                },
                "artist" => match api.get_artist_parsed(&id).await {
                    Ok(art) if art.radio_playlist_id.is_some() => {
                        api.get_watch_queue(None, art.radio_playlist_id.as_deref(), true, None)
                            .await
                    }
                    Ok(art) if !art.popular.is_empty() => {
                        api.get_watch_queue(Some(&art.popular[0].track_id), None, true, None)
                            .await
                    }
                    Ok(_) => Err(yt_api::YtError::Remote("No radio available for artist".into())),
                    Err(e) => Err(e),
                },
                _ => api.get_watch_queue(Some(&id), None, true, None).await,
            };

            match result {
                Ok(page) if !page.tracks.is_empty() => {
                    let station_title = if title.is_empty() {
                        page.tracks[0].title.clone()
                    } else {
                        title
                    };
                    let cover = page.tracks[0].cover.clone();
                    let ctx = PlayContext::with_uri(contexts::RADIO, seed_uri.clone())
                        .titled(station_title.clone())
                        .with_cover(cover);
                    player.play_items(page.tracks.clone(), 0, ctx);
                    snapshot.send_modify(|s| {
                        s.active = true;
                        s.loading = false;
                        s.station_title = station_title;
                        s.station_uri = seed_uri;
                        s.tracks = Arc::new(page.tracks);
                    });
                }
                Ok(_) => {
                    snapshot.send_modify(|s| {
                        s.loading = false;
                        s.error_text = "No radio tracks found".to_string();
                    });
                }
                Err(e) => {
                    snapshot.send_modify(|s| {
                        s.loading = false;
                        s.error_text = e.user_text();
                    });
                }
            }
        });
    }

    pub fn select(&self, seed_uri: String) {
        self.snapshot.send_modify(|s| {
            s.selected = seed_uri;
        });
    }

    pub fn open(&self, seed_uri: String) {
        let cur = self.snapshot.borrow().clone();
        if cur.station_uri == seed_uri && !cur.tracks.is_empty() {
            return;
        }
        self.play_station(seed_uri, String::new());
    }

    pub fn refresh(&self) {
        self.rebuild_seeds();
        let sel = self.snapshot.borrow().selected.clone();
        if !sel.is_empty() {
            self.play_station(sel, String::new());
        }
    }

    pub fn save(&self) {
        let snap = self.snapshot.borrow().clone();
        let ids: Vec<String> = snap
            .tracks
            .iter()
            .filter(|t| !t.track_id.is_empty())
            .map(|t| t.track_id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let title = if snap.station_title.is_empty() {
            "YouTube Music Radio".to_string()
        } else {
            format!("{} Radio", snap.station_title)
        };
        let api = self.auth.api();
        self.rt.spawn(async move {
            let _ = api.create_playlist(&title, "", "PRIVATE", &ids).await;
        });
    }

    pub fn snapshot(&self) -> WaveSnapshot {
        self.snapshot.borrow().clone()
    }
    pub fn watch(&self) -> watch::Receiver<WaveSnapshot> {
        self.snapshot.subscribe()
    }
}
