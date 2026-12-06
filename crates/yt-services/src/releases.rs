//! New releases (`FEmusic_new_releases`) via native InnerTube.

use std::sync::Arc;

use md3_model::PlaylistItem;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::watch;

use yt_api::parsers::item::ParsedItem;
use yt_player::PlayerHandle;

use crate::auth::{AuthEvent, AuthService};
use crate::history::HistoryService;
use crate::library::LibraryService;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewRelease {
    pub id: String,
    pub album_id: String,
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub artists: String,
    pub cover: String,
    pub explicit: bool,
    pub kind: String,
    pub date: String,
    pub date_label: String,
    pub group: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleasesSnapshot {
    pub loading: bool,
    pub radar: Option<PlaylistItem>,
    pub radar_checked: bool,
    pub releases: Arc<Vec<NewRelease>>,
    pub error_text: String,
}

pub struct ReleasesService {
    rt: Handle,
    auth: Arc<AuthService>,
    _library: Arc<LibraryService>,
    _history: Arc<HistoryService>,
    _player: PlayerHandle,
    snapshot: watch::Sender<ReleasesSnapshot>,
}

impl ReleasesService {
    pub fn new(
        rt: Handle,
        auth: Arc<AuthService>,
        library: Arc<LibraryService>,
        history: Arc<HistoryService>,
        player: PlayerHandle,
    ) -> Arc<Self> {
        let (snapshot, _) = watch::channel(ReleasesSnapshot::default());
        let svc = Arc::new(Self {
            rt: rt.clone(),
            auth: auth.clone(),
            _library: library,
            _history: history,
            _player: player,
            snapshot,
        });
        svc.refresh(false);

        let s2 = svc.clone();
        let mut auth_rx = auth.subscribe();
        rt.spawn(async move {
            loop {
                match auth_rx.recv().await {
                    Ok(AuthEvent::SignedIn(_) | AuthEvent::SignedOut) => s2.refresh(true),
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Err(_) => {}
                }
            }
        });
        svc
    }

    pub fn refresh(&self, force: bool) {
        if !force && !self.snapshot.borrow().releases.is_empty() {
            return;
        }
        let api = self.auth.api();
        let snapshot = self.snapshot.clone();
        self.rt.spawn(async move {
            snapshot.send_modify(|s| {
                s.loading = true;
                s.error_text.clear();
            });
            match api.get_new_releases().await {
                Ok(items) => {
                    let mut releases = Vec::new();
                    for item in items {
                        match item {
                            ParsedItem::Album(a) => releases.push(NewRelease {
                                id: a.album_id.clone(),
                                album_id: a.album_id,
                                uri: a.uri,
                                title: a.title,
                                artist: a.artists.clone(),
                                artists: a.artists,
                                cover: a.cover,
                                explicit: a.explicit,
                                kind: a.kind,
                                date: if a.year > 0 { a.year.to_string() } else { String::new() },
                                date_label: if a.year > 0 { a.year.to_string() } else { String::new() },
                                group: "New".into(),
                            }),
                            ParsedItem::Playlist(p, sub) => releases.push(NewRelease {
                                id: p.playlist_id.clone(),
                                album_id: p.playlist_id,
                                uri: p.uri,
                                title: p.title,
                                artist: sub.clone(),
                                artists: sub,
                                cover: p.cover,
                                kind: "Playlist".into(),
                                group: "New".into(),
                                ..Default::default()
                            }),
                            _ => {}
                        }
                    }
                    let _ = snapshot.send_replace(ReleasesSnapshot {
                        loading: false,
                        radar: None,
                        radar_checked: true,
                        releases: Arc::new(releases),
                        error_text: String::new(),
                    });
                }
                Err(e) => {
                    let _ = snapshot.send_replace(ReleasesSnapshot {
                        loading: false,
                        radar_checked: true,
                        error_text: e.user_text(),
                        ..Default::default()
                    });
                }
            }
        });
    }

    pub fn snapshot(&self) -> ReleasesSnapshot {
        self.snapshot.borrow().clone()
    }
    pub fn watch(&self) -> watch::Receiver<ReleasesSnapshot> {
        self.snapshot.subscribe()
    }
}
