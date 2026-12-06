//! Lyrics service: native `ANDROID_MUSIC` synced lyrics -> `mf_lyrics` synced fallback -> plain text.
//! Fixes the 1000x double-division timestamp bug and adds a generation guard against rapid-skip races.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::runtime::Handle;
use tokio::sync::watch;

use md3_model::TrackItem;
use mf_lyrics::{Line, LyricsFetcher, LyricsQuery, Word};
use yt_api::YtClient;
use yt_api::parsers::lyrics::ParsedLyrics;
use yt_player::{PlayerEvent, PlayerHandle};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LyricsStatus {
    #[default]
    Idle,
    Loading,
    Ok,
    NotFound,
    Error,
}

impl LyricsStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Loading => "loading",
            Self::Ok => "ok",
            Self::NotFound => "not_found",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricsSnapshot {
    pub track_id: String,
    pub status: LyricsStatus,
    pub source: String,
    pub kind: String,
    pub lines: Arc<Vec<Line>>,
}

pub struct LyricsService {
    rt: Handle,
    player: PlayerHandle,
    fetcher: Arc<LyricsFetcher>,
    api: Arc<YtClient>,
    snapshot: watch::Sender<LyricsSnapshot>,
    generation: Arc<AtomicU64>,
}

impl LyricsService {
    pub fn new(
        rt: Handle,
        player: PlayerHandle,
        fetcher: LyricsFetcher,
        api: Arc<YtClient>,
    ) -> Arc<Self> {
        let (snapshot, _) = watch::channel(LyricsSnapshot::default());
        let service = Arc::new(Self {
            rt: rt.clone(),
            player: player.clone(),
            fetcher: Arc::new(fetcher),
            api,
            snapshot,
            generation: Arc::new(AtomicU64::new(0)),
        });
        let s2 = service.clone();
        let mut sub = player.subscribe();
        rt.spawn(async move {
            loop {
                match sub.events.recv().await {
                    Ok(PlayerEvent::TrackChanged) => {
                        if let Some(track) = sub.snapshot.borrow().track.clone() {
                            s2.load(track);
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
        });
        service
    }

    fn load(&self, track: TrackItem) {
        if track.track_id.is_empty() {
            return;
        }
        let req_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let snapshot = self.snapshot.clone();
        let generation = self.generation.clone();
        let fetcher = self.fetcher.clone();
        let api = self.api.clone();
        let id = track.track_id.clone();

        let _ = snapshot.send_replace(LyricsSnapshot {
            track_id: id.clone(),
            status: LyricsStatus::Loading,
            ..Default::default()
        });

        self.rt.spawn(async move {
            let mut plain_fallback: Option<String> = None;

            // 1. Native InnerTube lyrics (ANDROID_MUSIC timed -> WEB_REMIX plain)
            if let Ok(Some(parsed)) = api.get_lyrics_parsed(&id).await {
                if generation.load(Ordering::SeqCst) != req_gen {
                    return;
                }
                match parsed {
                    ParsedLyrics::Timed(timed) => {
                        let lines: Vec<Line> = timed
                            .into_iter()
                            .filter(|l| !l.text.trim().is_empty())
                            .map(|l| {
                                let start_s = l.start_ms as f64 / 1000.0;
                                let end_s = (l.end_ms.max(l.start_ms + 500)) as f64 / 1000.0;
                                Line::words(
                                    start_s,
                                    end_s,
                                    vec![Word {
                                        s: start_s,
                                        e: end_s,
                                        x: l.text,
                                        p: None,
                                    }],
                                    false,
                                )
                            })
                            .collect();
                        if !lines.is_empty() {
                            let _ = snapshot.send_replace(LyricsSnapshot {
                                track_id: id,
                                status: LyricsStatus::Ok,
                                source: "YouTube Music".into(),
                                kind: "line".into(),
                                lines: Arc::new(lines),
                            });
                            return;
                        }
                    }
                    ParsedLyrics::Plain(text) => {
                        plain_fallback = Some(text);
                    }
                }
            }

            // 2. Try mf-lyrics (NetEase/Musixmatch/LRCLIB) for real synced lyrics before plain fallback
            let query = LyricsQuery {
                track_id: id.clone(),
                title: track.title.clone(),
                artist: track.artists.clone(),
                album: track.album.clone(),
                duration: (track.duration_ms as f64 / 1000.0).max(0.0),
            };
            let res = fetcher.fetch_cached(&query, None).await;
            if !res.lines.is_empty() {
                if generation.load(Ordering::SeqCst) != req_gen {
                    return;
                }
                let _ = snapshot.send_replace(LyricsSnapshot {
                    track_id: id,
                    status: LyricsStatus::Ok,
                    source: res.source,
                    kind: res.kind,
                    lines: Arc::new(res.lines),
                });
                return;
            }

            if generation.load(Ordering::SeqCst) != req_gen {
                return;
            }

            // 3. Plain YouTube Music lyrics fallback
            if let Some(plain) = plain_fallback {
                let raw_lines: Vec<&str> = plain
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                if !raw_lines.is_empty() {
                    let dur_s = (track.duration_ms as f64 / 1000.0).max(180.0);
                    let step = dur_s / raw_lines.len() as f64;
                    let lines: Vec<Line> = raw_lines
                        .into_iter()
                        .enumerate()
                        .map(|(i, l)| {
                            let s = i as f64 * step;
                            let e = s + step;
                            Line::words(
                                s,
                                e,
                                vec![Word {
                                    s,
                                    e,
                                    x: l.to_string(),
                                    p: None,
                                }],
                                true,
                            )
                        })
                        .collect();
                    let _ = snapshot.send_replace(LyricsSnapshot {
                        track_id: id,
                        status: LyricsStatus::Ok,
                        source: "YouTube Music".into(),
                        kind: "plain".into(),
                        lines: Arc::new(lines),
                    });
                    return;
                }
            }

            let _ = snapshot.send_replace(LyricsSnapshot {
                track_id: id,
                status: LyricsStatus::NotFound,
                ..Default::default()
            });
        });
    }

    pub fn retry(&self) {
        if let Some(track) = self.player.snapshot().track {
            self.load(track);
        }
    }

    pub fn snapshot(&self) -> LyricsSnapshot {
        self.snapshot.borrow().clone()
    }
    pub fn watch(&self) -> watch::Receiver<LyricsSnapshot> {
        self.snapshot.subscribe()
    }
}
