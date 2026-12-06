//! YouTube Music Home service (`FEmusic_home`): mood/genre chips, Quick Picks,
//! video/artist/tile shelves, and infinite-scroll continuations modeled on Metrolist.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use md3_model::{HomeChip, HomeShelf};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};

use mf_platform::SettingsStore;
use yt_player::PlayerHandle;

use crate::auth::{AuthEvent, AuthService};
use crate::history::HistoryService;
use crate::library::LibraryService;
use crate::releases::ReleasesService;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeSnapshot {
    pub loading: bool,
    pub loading_more: bool,
    pub has_more: bool,
    pub chips: Arc<Vec<HomeChip>>,
    pub active_chip: String,
    pub shelves: Arc<Vec<HomeShelf>>,
    pub error_text: String,
}

#[derive(Clone, Default)]
struct CachedFeed {
    shelves: Vec<HomeShelf>,
    continuation: Option<String>,
}

#[derive(Default)]
struct HomeState {
    chips: Vec<HomeChip>,
    active_chip: String,
    shelves: Vec<HomeShelf>,
    continuation: Option<String>,
    all_cache: Option<CachedFeed>,
    chip_cache: HashMap<String, CachedFeed>,
    loading_more: bool,
}

fn synthesize_speed_dial(shelves: &[HomeShelf]) -> Option<HomeShelf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<serde_json::Value> = Vec::new();
    // Pull top items round-robin from the first shelves (up to 18) for a compact 3-row YT Music Speed Dial.
    let eligible: Vec<&HomeShelf> = shelves
        .iter()
        .filter(|s| s.kind != "moods" && s.kind != "episode" && s.kind != "speed_dial")
        .take(4)
        .collect();
    if eligible.is_empty() {
        return None;
    }
    let max_len = eligible.iter().map(|s| s.items.len()).max().unwrap_or(0);
    for idx in 0..max_len {
        for shelf in &eligible {
            if let Some(item) = shelf.items.get(idx) {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .or_else(|| item.get("uri").and_then(|v| v.as_str()))
                    .unwrap_or("");
                if !id.is_empty() && seen.insert(id.to_string()) {
                    items.push(item.clone());
                    if items.len() >= 18 {
                        break;
                    }
                }
            }
        }
        if items.len() >= 18 {
            break;
        }
    }
    if items.len() < 6 {
        return None;
    }
    Some(HomeShelf {
        key: "speed_dial".to_string(),
        title: "Speed dial".to_string(),
        kind: "speed_dial".to_string(),
        strapline: String::new(),
        header_cover: String::new(),
        browse_id: String::new(),
        browse_params: String::new(),
        num_items_per_column: 3,
        items,
    })
}

pub struct HomeService {
    rt: Handle,
    auth: Arc<AuthService>,
    _player: PlayerHandle,
    _library: Arc<LibraryService>,
    _history: Arc<HistoryService>,
    _releases: Arc<ReleasesService>,
    _settings: Arc<SettingsStore>,
    state: Mutex<HomeState>,
    snapshot: watch::Sender<HomeSnapshot>,
}

impl HomeService {
    pub fn new(
        rt: Handle,
        auth: Arc<AuthService>,
        player: PlayerHandle,
        library: Arc<LibraryService>,
        history: Arc<HistoryService>,
        releases: Arc<ReleasesService>,
        settings: Arc<SettingsStore>,
    ) -> Arc<Self> {
        let (snapshot, _) = watch::channel(HomeSnapshot::default());
        let service = Arc::new(Self {
            rt: rt.clone(),
            auth: auth.clone(),
            _player: player,
            _library: library,
            _history: history,
            _releases: releases,
            _settings: settings,
            state: Mutex::new(HomeState::default()),
            snapshot,
        });

        // Initial load
        service.refresh(true);

        // Reload home when user signs in or signs out
        let svc = service.clone();
        let mut auth_rx = auth.subscribe();
        rt.spawn(async move {
            loop {
                match auth_rx.recv().await {
                    Ok(AuthEvent::SignedIn(_) | AuthEvent::SignedOut) => {
                        svc.clear_caches();
                        svc.refresh(true);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => svc.refresh(true),
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        service
    }

    fn clear_caches(&self) {
        let mut st = crate::lock(&self.state);
        st.all_cache = None;
        st.chip_cache.clear();
        st.active_chip.clear();
    }

    fn publish(&self, loading: bool, error_text: String) {
        let st = crate::lock(&self.state);
        let _ = self.snapshot.send_replace(HomeSnapshot {
            loading,
            loading_more: st.loading_more,
            has_more: st.continuation.is_some(),
            chips: Arc::new(st.chips.clone()),
            active_chip: st.active_chip.clone(),
            shelves: Arc::new(st.shelves.clone()),
            error_text,
        });
    }

    pub fn refresh(self: &Arc<Self>, force: bool) {
        if !force {
            let st = crate::lock(&self.state);
            if !st.shelves.is_empty() {
                return;
            }
        }
        let svc = self.clone();
        self.publish(true, String::new());
        self.rt.spawn(async move {
            let api = svc.auth.api();
            let (browse_id, params, active_key) = {
                let st = crate::lock(&svc.state);
                if st.active_chip.is_empty() {
                    (None, None, String::new())
                } else if let Some(c) = st.chips.iter().find(|c| c.key == st.active_chip) {
                    (Some(c.browse_id.clone()), Some(c.params.clone()), c.key.clone())
                } else {
                    (None, None, String::new())
                }
            };
            match api.get_home_page(browse_id.as_deref(), params.as_deref()).await {
                Ok(page) => {
                    {
                        let mut st = crate::lock(&svc.state);
                        if active_key.is_empty() && !page.chips.is_empty() {
                            st.chips = page.chips;
                        }
                        let mut shelves = page.shelves;
                        if active_key.is_empty() {
                            if let Some(sd) = synthesize_speed_dial(&shelves) {
                                shelves.insert(0, sd);
                            }
                        }
                        st.shelves = shelves;
                        st.continuation = page.continuation;
                        st.loading_more = false;
                        if active_key.is_empty() {
                            st.all_cache = Some(CachedFeed {
                                shelves: st.shelves.clone(),
                                continuation: st.continuation.clone(),
                            });
                        } else {
                            let cached = CachedFeed {
                                shelves: st.shelves.clone(),
                                continuation: st.continuation.clone(),
                            };
                            st.chip_cache.insert(active_key, cached);
                        }
                    }
                    svc.publish(false, String::new());
                    // Auto-prefetch 1 continuation page on unfiltered All (like Metrolist)
                    if svc.snapshot.borrow().active_chip.is_empty() && svc.snapshot.borrow().has_more {
                        svc.load_more();
                    }
                }
                Err(e) => {
                    svc.publish(false, e.user_text());
                }
            }
        });
    }

    pub fn select_chip(self: &Arc<Self>, key: &str) {
        let target = {
            let mut st = crate::lock(&self.state);
            if st.active_chip == key || key.is_empty() {
                // Deselect back to All
                st.active_chip.clear();
                if let Some(cached) = st.all_cache.clone() {
                    st.shelves = cached.shelves;
                    st.continuation = cached.continuation;
                    st.loading_more = false;
                    drop(st);
                    self.publish(false, String::new());
                    return;
                }
                None
            } else {
                st.active_chip = key.to_string();
                if let Some(cached) = st.chip_cache.get(key).cloned() {
                    st.shelves = cached.shelves;
                    st.continuation = cached.continuation;
                    st.loading_more = false;
                    drop(st);
                    self.publish(false, String::new());
                    return;
                }
                st.chips.iter().find(|c| c.key == key).cloned()
            }
        };
        let _ = target;
        self.refresh(true);
    }

    pub fn load_more(self: &Arc<Self>) {
        let token = {
            let mut st = crate::lock(&self.state);
            if st.loading_more {
                return;
            }
            let Some(tok) = st.continuation.clone() else {
                return;
            };
            st.loading_more = true;
            tok
        };
        self.publish(false, String::new());
        let svc = self.clone();
        self.rt.spawn(async move {
            let api = svc.auth.api();
            match api.get_home_continuation(&token).await {
                Ok(page) => {
                    {
                        let mut st = crate::lock(&svc.state);
                        let existing: HashSet<String> =
                            st.shelves.iter().map(|s| s.key.clone()).collect();
                        for shelf in page.shelves {
                            if !existing.contains(&shelf.key) {
                                st.shelves.push(shelf);
                            }
                        }
                        st.continuation = page.continuation;
                        st.loading_more = false;
                        if st.active_chip.is_empty() {
                            st.all_cache = Some(CachedFeed {
                                shelves: st.shelves.clone(),
                                continuation: st.continuation.clone(),
                            });
                        }
                    }
                    svc.publish(false, String::new());
                }
                Err(_) => {
                    crate::lock(&svc.state).loading_more = false;
                    svc.publish(false, String::new());
                }
            }
        });
    }

    pub fn watch(&self) -> watch::Receiver<HomeSnapshot> {
        self.snapshot.subscribe()
    }

    pub fn snapshot(&self) -> HomeSnapshot {
        self.snapshot.borrow().clone()
    }
}
