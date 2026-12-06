//! PlayerHandle actor: Metrolist-grade dual-list shuffle, 3-section queue
//! (Current -> Manual -> Context), native InnerTube streaming + radio autoplay.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use md3_model::{DeviceItem, PlayContext, QueueRow, QueueSection, TrackItem};
use tokio::sync::{broadcast, mpsc, watch};

use yt_api::YtClient;

use super::audio::Audio;
use super::{
    LocalPlayback, PlayerConfig, PlayerEvent, PlayerSnapshot, Repeat, Target, VideoQuality, codec_label,
};

enum Command {
    PlayItems(Vec<TrackItem>, usize, PlayContext),
    PlayUris(Vec<String>, usize, PlayContext),
    PlayIndex(usize),
    TogglePlay,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    SeekMs(i64),
    SeekRelative(i64),
    PlayQueueRow(u64),
    PlayContext(PlayContext, Option<String>, Option<bool>),
    PlayEpisode(String, i64),
    ShuffleFrom(Vec<TrackItem>, PlayContext),
    AddToQueue(Vec<TrackItem>),
    AddUriToQueue(String),
    InsertManual(TrackItem, usize),
    MoveManual(usize, usize),
    ClearManualQueue,
    SetVolume(f64),
    SetVideoQuality(i32),
    SetShuffle(bool),
    SetRepeat(Repeat),
    SetLevelsWanted(bool),
    Remember(TrackItem),
    EnrichRow {
        queue_gen: u64,
        track_id: String,
        meta: StreamMeta,
    },
    RadioRows {
        queue_gen: u64,
        tracks: Vec<TrackItem>,
        continuation: Option<String>,
    },
    SetAutoplay(bool),
    TransferHere,
    CoverReady(String),
    Shutdown,
}

struct State {
    snapshot: PlayerSnapshot,
    /// Canonical unshuffled context order.
    original: Vec<QueueRow>,
    /// Active playback order of context tracks (shuffled or unshuffled).
    displayed: Vec<QueueRow>,
    /// Index of the current context track in `displayed`.
    index: Option<usize>,
    /// User-queued "Next in queue" tracks (played IMMEDIATELY after current).
    manual: VecDeque<QueueRow>,
    /// If the currently playing track was popped from `manual`, it lives here
    /// while `index` remains parked at the last played context track.
    active_manual: Option<QueueRow>,
    /// Continuation token for infinite YouTube Music radio autoplay.
    radio_continuation: Option<String>,
    radio_fetching: bool,
    uid: u64,
    autoplay: bool,
    playing: bool,
    position_ms: i64,
    duration_ms: i64,
    volume: f64,
    shuffle: bool,
    repeat: Repeat,
    context: PlayContext,
    load_seq: u64,
    queue_gen: u64,
    remembered: HashMap<String, TrackItem>,
}

impl State {
    fn current_row(&self) -> Option<&QueueRow> {
        self.active_manual
            .as_ref()
            .or_else(|| self.index.and_then(|i| self.displayed.get(i)))
    }

    fn current_row_mut(&mut self) -> Option<&mut QueueRow> {
        if self.active_manual.is_some() {
            return self.active_manual.as_mut();
        }
        self.index.and_then(|i| self.displayed.get_mut(i))
    }

    fn upcoming_context_slice(&self) -> &[QueueRow] {
        match self.index {
            Some(i) if i + 1 < self.displayed.len() => &self.displayed[i + 1..],
            _ => &[],
        }
    }

    /// Project the queue into the exact 3-section order `QueueView.qml` expects:
    /// 1. `[Current]` (1 row at index 0)
    /// 2. `[Manual...]` ("Next in queue", plays immediately next)
    /// 3. `[Context...]` ("Next from ...", upcoming tracks in `displayed`)
    fn projected_rows(&self) -> Vec<QueueRow> {
        let mut out = Vec::new();
        if let Some(cur) = self.current_row() {
            let mut r = cur.clone();
            r.section = QueueSection::Current;
            out.push(r);
        }
        for m in &self.manual {
            let mut r = m.clone();
            r.section = QueueSection::Manual;
            out.push(r);
        }
        for c in self.upcoming_context_slice() {
            let mut r = c.clone();
            r.section = QueueSection::Context;
            out.push(r);
        }
        out
    }

    fn alloc_uid(&mut self) -> u64 {
        self.uid += 1;
        self.uid
    }
}

pub struct PlayerHandle {
    snapshot_tx: watch::Sender<PlayerSnapshot>,
    events_tx: broadcast::Sender<PlayerEvent>,
    cmd: mpsc::UnboundedSender<Command>,
    config: PlayerConfig,
}

impl Clone for PlayerHandle {
    fn clone(&self) -> Self {
        Self {
            snapshot_tx: self.snapshot_tx.clone(),
            events_tx: self.events_tx.clone(),
            cmd: self.cmd.clone(),
            config: self.config.clone(),
        }
    }
}

impl PlayerHandle {
    pub fn start(
        rt: &tokio::runtime::Handle,
        config: PlayerConfig,
        client: Arc<YtClient>,
    ) -> anyhow::Result<Self> {
        let config_clone = config.clone();
        let (snapshot_tx, _) = watch::channel(PlayerSnapshot {
            volume: config.volume,
            local: LocalPlayback::Ready {
                device_id: "this-computer".into(),
            },
            is_local: true,
            can_control: true,
            can_set_volume: true,
            target: Target::Local,
            ..Default::default()
        });
        let (events_tx, _) = broadcast::channel(256);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let snapshot_tx2 = snapshot_tx.clone();
        let events_tx2 = events_tx.clone();
        let cmd_tx2 = cmd_tx.clone();
        rt.spawn(async move {
            run(cmd_rx, cmd_tx2, snapshot_tx2, events_tx2, config_clone, client).await;
        });
        Ok(Self {
            snapshot_tx,
            events_tx,
            cmd: cmd_tx,
            config,
        })
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snapshot_tx.borrow().clone()
    }
    pub fn watch(&self) -> watch::Receiver<PlayerSnapshot> {
        self.snapshot_tx.subscribe()
    }
    pub fn subscribe(&self) -> super::PlayerSubscription {
        super::PlayerSubscription {
            snapshot: self.snapshot_tx.subscribe(),
            events: self.events_tx.subscribe(),
        }
    }
    fn send(&self, cmd: Command) {
        let _ = self.cmd.send(cmd);
    }

    pub fn play_items(&self, items: Vec<TrackItem>, row: usize, context: PlayContext) {
        self.send(Command::PlayItems(items, row, context));
    }
    pub fn shuffle_from(&self, items: Vec<TrackItem>, context: PlayContext) {
        self.send(Command::ShuffleFrom(items, context));
    }
    pub fn play_index(&self, index: usize) {
        self.send(Command::PlayIndex(index));
    }
    pub fn toggle_play(&self) {
        self.send(Command::TogglePlay);
    }
    pub fn play(&self) {
        self.send(Command::Play);
    }
    pub fn pause(&self) {
        self.send(Command::Pause);
    }
    pub fn stop(&self) {
        self.send(Command::Stop);
    }
    pub fn next(&self) {
        self.send(Command::Next);
    }
    pub fn previous(&self) {
        self.send(Command::Previous);
    }
    pub fn seek_ms(&self, ms: i64) {
        self.send(Command::SeekMs(ms));
    }
    pub fn seek_relative(&self, delta: i64) {
        self.send(Command::SeekRelative(delta));
    }
    pub fn play_queue_row(&self, uid: u64) {
        self.send(Command::PlayQueueRow(uid));
    }
    pub fn play_context(
        &self,
        context: PlayContext,
        offset_uri: Option<String>,
        play: Option<bool>,
    ) {
        self.send(Command::PlayContext(context, offset_uri, play));
    }
    pub fn play_episode(&self, uri: String, position_ms: i64) {
        self.send(Command::PlayEpisode(uri, position_ms));
    }
    pub fn play_uris(&self, uris: Vec<String>, index: usize, context: PlayContext) {
        self.send(Command::PlayUris(uris, index, context));
    }
    pub fn add_to_queue(&self, tracks: Vec<TrackItem>) {
        self.send(Command::AddToQueue(tracks));
    }
    pub fn add_uri_to_queue(&self, uri: String) {
        self.send(Command::AddUriToQueue(uri));
    }
    pub fn insert_manual(&self, track: TrackItem, at: usize) {
        self.send(Command::InsertManual(track, at));
    }
    pub fn move_manual(&self, from: usize, to: usize) {
        self.send(Command::MoveManual(from, to));
    }
    pub fn clear_manual_queue(&self) {
        self.send(Command::ClearManualQueue);
    }
    pub fn transfer_here(&self) {
        self.send(Command::TransferHere);
    }
    pub fn set_volume(&self, volume: f64) {
        self.send(Command::SetVolume(volume));
    }
    pub fn set_video_quality(&self, height: i32) {
        self.send(Command::SetVideoQuality(height));
    }
    pub fn set_shuffle(&self, shuffle: bool) {
        self.send(Command::SetShuffle(shuffle));
    }
    pub fn set_repeat(&self, repeat: Repeat) {
        self.send(Command::SetRepeat(repeat));
    }
    pub fn set_levels_wanted(&self, wanted: bool) {
        self.send(Command::SetLevelsWanted(wanted));
    }
    pub fn remember(&self, track: TrackItem) {
        self.send(Command::Remember(track));
    }
    pub fn set_autoplay(&self, autoplay: bool) {
        self.send(Command::SetAutoplay(autoplay));
    }
    pub fn shutdown(&self) {
        self.send(Command::Shutdown);
    }
}

async fn run(
    mut cmd: mpsc::UnboundedReceiver<Command>,
    cmd_tx: mpsc::UnboundedSender<Command>,
    snapshot_tx: watch::Sender<PlayerSnapshot>,
    events_tx: broadcast::Sender<PlayerEvent>,
    config: PlayerConfig,
    client: Arc<YtClient>,
) {
    let mut state = State {
        snapshot: PlayerSnapshot {
            volume: config.volume,
            local: LocalPlayback::Ready {
                device_id: "this-computer".into(),
            },
            is_local: true,
            can_control: true,
            can_set_volume: true,
            ..Default::default()
        },
        original: Vec::new(),
        displayed: Vec::new(),
        index: None,
        manual: VecDeque::new(),
        active_manual: None,
        radio_continuation: None,
        radio_fetching: false,
        uid: 0,
        autoplay: true,
        playing: false,
        position_ms: 0,
        duration_ms: 0,
        volume: config.volume,
        shuffle: false,
        repeat: Repeat::Off,
        context: PlayContext::default(),
        load_seq: 0,
        queue_gen: 0,
        remembered: HashMap::new(),
    };
    let audio = Audio::new(config.volume);
    let mut rng = Rng::new();
    let (load_tx, mut load_rx) = mpsc::unbounded_channel::<LoadDone>();
    let (tick_tx, mut tick_rx) = mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            interval.tick().await;
            if tick_tx.send(()).is_err() {
                break;
            }
        }
    });

    let emit = |snapshot_tx: &watch::Sender<PlayerSnapshot>,
                events_tx: &broadcast::Sender<PlayerEvent>,
                state: &State,
                event: PlayerEvent| {
        let rows = state.projected_rows();
        let has_current = state.current_row().is_some();
        let mut snap = state.snapshot.clone();
        snap.queue = Arc::new(rows);
        snap.playing = state.playing;
        snap.position_ms = state.position_ms;
        snap.duration_ms = state.duration_ms;
        snap.volume = state.volume;
        snap.shuffle = state.shuffle;
        snap.repeat = state.repeat;
        snap.context = state.context.clone();
        snap.track = state.current_row().map(|r| r.track.clone());
        snap.current_index = if has_current { 0 } else { -1 };
        snap.manual_count = state.manual.len() as i32;
        snap.context_remaining = state.upcoming_context_slice().len() as i32;
        snap.can_clear_queue = !state.manual.is_empty();
        snap.queue_reorderable = true;
        snap.is_local = true;
        snap.can_control = true;
        snap.can_set_volume = true;
        snap.target = Target::Local;
        snap.device = Some(DeviceItem {
            id: "this-computer".into(),
            name: "This computer".into(),
            kind: "computer".into(),
            is_active: true,
            is_this_computer: true,
            is_restricted: false,
            supports_volume: true,
            volume: (state.volume * 100.0) as i32,
            source: "local".into(),
        });
        let _ = snapshot_tx.send_replace(snap);
        let _ = events_tx.send(event);
    };

    loop {
        tokio::select! {
            msg = cmd.recv() => {
                let Some(msg) = msg else { break };
                match msg {
                    Command::Shutdown => break,
                    Command::TogglePlay => {
                        state.playing = !state.playing;
                        audio.set_paused(!state.playing);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                    }
                    Command::Play => {
                        state.playing = true;
                        audio.set_paused(false);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                    }
                    Command::Pause => {
                        state.playing = false;
                        audio.set_paused(true);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                    }
                    Command::Stop => {
                        audio.stop();
                        state.playing = false;
                        state.position_ms = 0;
                        state.snapshot.video_url.clear();
                        state.snapshot.video_quality = 0;
                        state.snapshot.video_qualities.clear();
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                    }
                    Command::Next => {
                        if advance_next(&mut state) {
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                            maybe_prefetch_radio(&mut state, &client, &cmd_tx);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                        }
                    }
                    Command::Previous => {
                        if state.position_ms > 3000 {
                            state.position_ms = 0;
                            audio.seek(0);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::PositionChanged);
                        } else if advance_prev(&mut state) {
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                        }
                    }
                    Command::SeekMs(ms) => {
                        state.position_ms = ms.max(0);
                        audio.seek(ms.max(0));
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::PositionChanged);
                    }
                    Command::SeekRelative(delta) => {
                        let target = (state.position_ms + delta).max(0);
                        state.position_ms = target;
                        audio.seek(target);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::PositionChanged);
                    }
                    Command::SetVolume(v) => {
                        state.volume = v.clamp(0.0, 1.0);
                        audio.set_volume(state.volume);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::VolumeChanged);
                    }
                    Command::SetVideoQuality(height) => {
                        let picked = if height <= 0 {
                            state
                                .snapshot
                                .video_qualities
                                .iter()
                                .find(|q| q.height <= 720)
                                .or_else(|| state.snapshot.video_qualities.last())
                        } else {
                            state
                                .snapshot
                                .video_qualities
                                .iter()
                                .find(|q| q.height == height)
                                .or_else(|| state.snapshot.video_qualities.first())
                        };
                        if let Some(q) = picked {
                            if state.snapshot.video_url != q.url || state.snapshot.video_quality != q.height {
                                state.snapshot.video_url = q.url.clone();
                                state.snapshot.video_quality = q.height;
                                emit(&snapshot_tx, &events_tx, &state, PlayerEvent::VideoChanged);
                            }
                        }
                    }
                    Command::SetShuffle(s) => {
                        if state.shuffle != s {
                            apply_shuffle(&mut state, s, &mut rng);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::ModeChanged);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                        }
                    }
                    Command::SetRepeat(r) => {
                        state.repeat = r;
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::ModeChanged);
                    }
                    Command::SetLevelsWanted(wanted) => {
                        state.snapshot.levels_wanted = wanted;
                        if !wanted {
                            state.snapshot.level = 0.0;
                        }
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::LevelChanged);
                    }
                    Command::SetAutoplay(autoplay) => {
                        state.autoplay = autoplay;
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                    }
                    Command::Remember(track) => {
                        if !track.track_id.is_empty() {
                            state.remembered.insert(track.track_id.clone(), track);
                        }
                    }
                    Command::EnrichRow { queue_gen, track_id, meta } => {
                        if queue_gen == state.queue_gen {
                            let mut changed = false;
                            if let Some(r) = &mut state.active_manual {
                                if r.track.track_id == track_id {
                                    changed |= fill_row(&mut r.track, &meta);
                                }
                            }
                            for r in state.displayed.iter_mut().chain(state.original.iter_mut()).chain(state.manual.iter_mut()) {
                                if r.track.track_id == track_id {
                                    changed |= fill_row(&mut r.track, &meta);
                                }
                            }
                            if changed {
                                emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                            }
                        }
                    }
                    Command::RadioRows { queue_gen, tracks, continuation } => {
                        if queue_gen != state.queue_gen {
                            continue;
                        }
                        state.radio_fetching = false;
                        state.radio_continuation = continuation;
                        let queued: HashSet<String> = state
                            .displayed
                            .iter()
                            .chain(state.manual.iter())
                            .chain(state.active_manual.iter())
                            .map(|r| r.track.track_id.clone())
                            .collect();
                        let mut added = false;
                        for track in tracks {
                            if track.track_id.is_empty() || queued.contains(&track.track_id) {
                                continue;
                            }
                            let uid = state.alloc_uid();
                            let row = QueueRow {
                                section: QueueSection::Context,
                                uid,
                                track,
                            };
                            state.original.push(row.clone());
                            state.displayed.push(row);
                            added = true;
                        }
                        if added {
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                        }
                    }
                    Command::CoverReady(path) => {
                        state.snapshot.cover_file = path;
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::CoverFileChanged);
                    }
                    Command::TransferHere => {
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::DeviceChanged);
                    }
                    Command::PlayItems(tracks, row, context) => {
                        state.context = context;
                        let shuf = state.shuffle;
                        if plays_as_list(&state.context) {
                            set_queue(&mut state, tracks, row, shuf, &mut rng);
                        } else {
                            let track = tracks.into_iter().nth(row).unwrap_or_default();
                            set_queue(&mut state, vec![track], 0, false, &mut rng);
                            spawn_radio(&mut state, &client, &cmd_tx);
                        }
                        spawn_enrichment(&state, &client, &cmd_tx);
                        state.position_ms = 0;
                        play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                    }
                    Command::ShuffleFrom(tracks, context) => {
                        state.context = context;
                        state.shuffle = true;
                        let start = rng.below(tracks.len().max(1));
                        set_queue(&mut state, tracks, start, true, &mut rng);
                        if !plays_as_list(&state.context) {
                            spawn_radio(&mut state, &client, &cmd_tx);
                        }
                        spawn_enrichment(&state, &client, &cmd_tx);
                        state.position_ms = 0;
                        play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                    }
                    Command::PlayIndex(i) => {
                        if i < state.displayed.len() {
                            state.active_manual = None;
                            state.index = Some(i);
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                        }
                    }
                    Command::PlayQueueRow(uid) => {
                        if let Some(pos) = state.manual.iter().position(|r| r.uid == uid) {
                            // Drop manual rows before the clicked one and play it
                            for _ in 0..pos {
                                state.manual.pop_front();
                            }
                            state.active_manual = state.manual.pop_front();
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                        } else if let Some(pos) = state.displayed.iter().position(|r| r.uid == uid) {
                            state.active_manual = None;
                            state.index = Some(pos);
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                            maybe_prefetch_radio(&mut state, &client, &cmd_tx);
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                        }
                    }
                    Command::PlayUris(uris, index, context) => {
                        state.context = context;
                        let tracks: Vec<TrackItem> = uris
                            .iter()
                            .map(|u| {
                                let id = u.rsplit(':').next().unwrap_or(u).to_string();
                                TrackItem {
                                    track_id: id.clone(),
                                    uri: u.clone(),
                                    title: id,
                                    ..Default::default()
                                }
                            })
                            .collect();
                        let shuf = state.shuffle;
                        if plays_as_list(&state.context) {
                            set_queue(&mut state, tracks, index, shuf, &mut rng);
                        } else {
                            let track = tracks.into_iter().nth(index).unwrap_or_default();
                            set_queue(&mut state, vec![track], 0, false, &mut rng);
                            spawn_radio(&mut state, &client, &cmd_tx);
                        }
                        spawn_enrichment(&state, &client, &cmd_tx);
                        state.position_ms = 0;
                        play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                    }
                    Command::PlayContext(context, offset_uri, shuffle) => {
                        state.context = context.clone();
                        if let Some(s) = shuffle {
                            state.shuffle = s;
                        }
                        if let Some(uri) = &context.context_uri {
                            let kind = yt_api::util::uri_kind(uri).unwrap_or("");
                            let id = uri.rsplit(':').next().unwrap_or("").to_string();
                            match kind {
                                "track" | "episode" => {
                                    let track = TrackItem {
                                        track_id: id.clone(),
                                        uri: uri.clone(),
                                        title: id,
                                        ..Default::default()
                                    };
                                    set_queue(&mut state, vec![track], 0, false, &mut rng);
                                    spawn_enrichment(&state, &client, &cmd_tx);
                                    spawn_radio(&mut state, &client, &cmd_tx);
                                    state.position_ms = 0;
                                    play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                }
                                "playlist" => {
                                    if let Ok(pl) = client.get_playlist_parsed(&id).await {
                                        if !pl.tracks.is_empty() {
                                            if state.context.title.is_empty() {
                                                state.context.title = pl.item.title;
                                            }
                                            if state.context.cover.is_empty() {
                                                state.context.cover = pl.item.cover;
                                            }
                                            let shuf = state.shuffle;
                                            let start = start_index(&pl.tracks, offset_uri.as_deref(), shuf, &mut rng);
                                            set_queue(&mut state, pl.tracks, start, shuf, &mut rng);
                                            state.position_ms = 0;
                                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                        }
                                    }
                                }
                                "album" => {
                                    if let Ok(alb) = client.get_album_parsed(&id).await {
                                        if !alb.tracks.is_empty() {
                                            if state.context.title.is_empty() {
                                                state.context.title = alb.info.item.title;
                                            }
                                            if state.context.cover.is_empty() {
                                                state.context.cover = alb.info.item.cover;
                                            }
                                            let shuf = state.shuffle;
                                            let start = start_index(&alb.tracks, offset_uri.as_deref(), shuf, &mut rng);
                                            set_queue(&mut state, alb.tracks, start, shuf, &mut rng);
                                            state.position_ms = 0;
                                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                        }
                                    }
                                }
                                "artist" => {
                                    if let Ok(art) = client.get_artist_parsed(&id).await {
                                        let tracks = if !art.popular.is_empty() {
                                            art.popular
                                        } else if let Some(rpl) = art.radio_playlist_id {
                                            client
                                                .get_watch_queue(None, Some(&rpl), true, None)
                                                .await
                                                .map(|p| p.tracks)
                                                .unwrap_or_default()
                                        } else {
                                            vec![]
                                        };
                                        if !tracks.is_empty() {
                                            if state.context.title.is_empty() {
                                                state.context.title = art.info.item.name;
                                            }
                                            if state.context.cover.is_empty() {
                                                state.context.cover = art.info.item.cover;
                                            }
                                            let shuf = state.shuffle;
                                            let start = start_index(&tracks, offset_uri.as_deref(), shuf, &mut rng);
                                            set_queue(&mut state, tracks, start, shuf, &mut rng);
                                            state.position_ms = 0;
                                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                        }
                                    }
                                }
                                _ => {
                                    if let Some(off) = offset_uri {
                                        let off_id = off.rsplit(':').next().unwrap_or("").to_string();
                                        let track = TrackItem {
                                            track_id: off_id.clone(),
                                            uri: off.clone(),
                                            title: off_id,
                                            ..Default::default()
                                        };
                                        set_queue(&mut state, vec![track], 0, false, &mut rng);
                                        spawn_enrichment(&state, &client, &cmd_tx);
                                        spawn_radio(&mut state, &client, &cmd_tx);
                                        state.position_ms = 0;
                                        play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                    }
                                }
                            }
                        } else if let Some(off) = &offset_uri {
                            let off_id = off.rsplit(':').next().unwrap_or("").to_string();
                            let track = TrackItem {
                                track_id: off_id.clone(),
                                uri: off.clone(),
                                title: off_id,
                                ..Default::default()
                            };
                            set_queue(&mut state, vec![track], 0, false, &mut rng);
                            spawn_enrichment(&state, &client, &cmd_tx);
                            spawn_radio(&mut state, &client, &cmd_tx);
                            state.position_ms = 0;
                            play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                        }
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                    }
                    Command::PlayEpisode(uri, _pos) => {
                        let id = uri.rsplit(':').next().unwrap_or(&uri).to_string();
                        let track = TrackItem {
                            track_id: id.clone(),
                            uri: uri.clone(),
                            title: id,
                            is_episode: true,
                            ..Default::default()
                        };
                        set_queue(&mut state, vec![track], 0, false, &mut rng);
                        spawn_enrichment(&state, &client, &cmd_tx);
                        state.position_ms = 0;
                        play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                    }
                    Command::AddToQueue(tracks) => {
                        for t in tracks {
                            let uid = state.alloc_uid();
                            state.manual.push_back(QueueRow {
                                section: QueueSection::Manual,
                                uid,
                                track: t,
                            });
                        }
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                    }
                    Command::AddUriToQueue(uri) => {
                        let id = uri.rsplit(':').next().unwrap_or(&uri).to_string();
                        let bare = TrackItem {
                            track_id: id.clone(),
                            uri: uri.clone(),
                            title: id,
                            ..Default::default()
                        };
                        let track = remember_or(&state.remembered, bare);
                        let uid = state.alloc_uid();
                        state.manual.push_back(QueueRow {
                            section: QueueSection::Manual,
                            uid,
                            track,
                        });
                        spawn_enrichment(&state, &client, &cmd_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                    }
                    Command::InsertManual(track, at) => {
                        let track = remember_or(&state.remembered, track);
                        let uid = state.alloc_uid();
                        let at = at.min(state.manual.len());
                        state.manual.insert(
                            at,
                            QueueRow {
                                section: QueueSection::Manual,
                                uid,
                                track,
                            },
                        );
                        spawn_enrichment(&state, &client, &cmd_tx);
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                    }
                    Command::MoveManual(from, to) => {
                        if from < state.manual.len() && to < state.manual.len() {
                            if let Some(row) = state.manual.remove(from) {
                                state.manual.insert(to, row);
                            }
                        }
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                    }
                    Command::ClearManualQueue => {
                        state.manual.clear();
                        emit(&snapshot_tx, &events_tx, &state, PlayerEvent::QueueChanged);
                    }
                }
            }
            Some(done) = load_rx.recv() => {
                if done.seq == state.load_seq {
                    match done.result {
                        Ok(loaded) => {
                            state.snapshot.codec = codec_label((loaded.bitrate / 1000) as u16);
                            state.snapshot.video_url = loaded.video_url;
                            state.snapshot.video_quality = loaded.video_quality;
                            state.snapshot.video_qualities = loaded.video_qualities;
                            match loaded.data {
                                LoadedData::File(bytes) => audio.load_bytes(bytes),
                                LoadedData::Stream { url, content_length, send_cdn_headers } => {
                                    audio.load_stream(url, content_length, send_cdn_headers)
                                }
                            }
                            state.snapshot.buffering = false;
                            state.playing = true;
                            apply_meta(&mut state, loaded.meta);
                            let (cover_url, track_id) = state
                                .current_row()
                                .map(|r| (r.track.cover.clone(), r.track.track_id.clone()))
                                .unwrap_or_default();
                            if !cover_url.is_empty() && !track_id.is_empty() {
                                let cover_dir = config.cover_dir.clone();
                                let http = config.http.clone();
                                let cmd_tx = cmd_tx.clone();
                                tokio::spawn(async move {
                                    let safe: String = track_id
                                        .chars()
                                        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                                        .collect();
                                    let out_path = cover_dir.join(format!("{safe}.jpg"));
                                    if !out_path.exists() {
                                        if let Ok(resp) = http.get(&cover_url).send().await {
                                            if let Ok(bytes) = resp.bytes().await {
                                                let _ = std::fs::create_dir_all(&cover_dir);
                                                let _ = std::fs::write(&out_path, &bytes);
                                            }
                                        }
                                    }
                                    if out_path.is_file() {
                                        let _ = cmd_tx.send(Command::CoverReady(out_path.to_string_lossy().to_string()));
                                    }
                                });
                            }
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                        }
                        Err(message) => {
                            state.snapshot.error_text = message;
                            state.snapshot.buffering = false;
                            state.playing = false;
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::ErrorChanged);
                        }
                    }
                }
            }
            _ = tick_rx.recv() => {
                if let Some(message) = audio.take_error() {
                    state.snapshot.error_text = message;
                    state.snapshot.buffering = false;
                    state.playing = false;
                    emit(&snapshot_tx, &events_tx, &state, PlayerEvent::ErrorChanged);
                } else if state.playing {
                    if audio.take_ended() {
                        if state.duration_ms > 0 && state.position_ms + 5_000 < state.duration_ms {
                            state.snapshot.error_text =
                                "Playback stopped early — the stream was interrupted".to_string();
                            state.snapshot.buffering = false;
                            state.playing = false;
                            audio.stop();
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::ErrorChanged);
                            continue;
                        }
                        state.position_ms = state.duration_ms;
                        if let Some(track) = state.current_row().map(|r| r.track.clone()) {
                            let _ = events_tx.send(PlayerEvent::TrackEnded(super::TrackEnded {
                                track,
                                context: state.context.clone(),
                                played: state.position_ms as f64 / 1000.0,
                                end: state.duration_ms as f64 / 1000.0,
                                natural: true,
                                local: true,
                            }));
                        }
                        match state.repeat {
                            Repeat::One => {
                                state.position_ms = 0;
                                play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                            }
                            Repeat::All => {
                                if state.autoplay {
                                    if !advance_next(&mut state) && !state.displayed.is_empty() {
                                        state.active_manual = None;
                                        state.index = Some(0);
                                    }
                                    state.position_ms = 0;
                                    play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                    emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                                } else {
                                    state.playing = false;
                                    audio.stop();
                                    emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                                }
                            }
                            Repeat::Off => {
                                if state.autoplay && advance_next(&mut state) {
                                    state.position_ms = 0;
                                    play_current(&mut state, &audio, &config, client.clone(), &load_tx);
                                    maybe_prefetch_radio(&mut state, &client, &cmd_tx);
                                    emit(&snapshot_tx, &events_tx, &state, PlayerEvent::TrackChanged);
                                } else {
                                    state.playing = false;
                                    audio.stop();
                                    emit(&snapshot_tx, &events_tx, &state, PlayerEvent::StateChanged);
                                }
                            }
                        }
                    } else {
                        let position = audio.position_ms();
                        if position != state.position_ms {
                            state.position_ms = position;
                            emit(&snapshot_tx, &events_tx, &state, PlayerEvent::PositionChanged);
                        }
                        if state.snapshot.levels_wanted {
                            let level = audio.level() as f64;
                            if (level - state.snapshot.level).abs() > 0.005 {
                                state.snapshot.level = level;
                                emit(&snapshot_tx, &events_tx, &state, PlayerEvent::LevelChanged);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn start_index(
    tracks: &[TrackItem],
    offset_uri: Option<&str>,
    shuffle: bool,
    rng: &mut Rng,
) -> usize {
    if let Some(off) = offset_uri.filter(|s| !s.is_empty()) {
        let off_id = off.rsplit(':').next().unwrap_or(off);
        if let Some(pos) = tracks
            .iter()
            .position(|t| t.uri == off || t.track_id == off_id)
        {
            return pos;
        }
    }
    if shuffle {
        rng.below(tracks.len().max(1))
    } else {
        0
    }
}

fn set_queue(
    state: &mut State,
    tracks: Vec<TrackItem>,
    start: usize,
    shuffle: bool,
    rng: &mut Rng,
) {
    state.original.clear();
    state.displayed.clear();
    state.active_manual = None;
    state.radio_continuation = None;
    state.radio_fetching = false;
    state.queue_gen += 1;

    for t in tracks {
        let t = remember_or(&state.remembered, t);
        let uid = state.alloc_uid();
        state.original.push(QueueRow {
            section: QueueSection::Context,
            uid,
            track: t,
        });
    }
    if state.original.is_empty() {
        state.index = None;
        return;
    }

    let start = start.min(state.original.len() - 1);
    if shuffle {
        // Pin starting track at index 0, shuffle all remaining tracks into `displayed`
        let mut rest: Vec<QueueRow> = state
            .original
            .iter()
            .enumerate()
            .filter_map(|(i, r)| (i != start).then(|| r.clone()))
            .collect();
        shuffle_slice(&mut rest, rng);
        state.displayed.push(state.original[start].clone());
        state.displayed.extend(rest);
        state.index = Some(0);
    } else {
        state.displayed = state.original.clone();
        state.index = Some(start);
    }
}

/// Metrolist dual-list shuffle toggle:
/// - ON: pins played prefix (`displayed[..=cur]`) and shuffles upcoming tracks in place.
/// - OFF: restores canonical `original` order for upcoming tracks without interrupting playback.
fn apply_shuffle(state: &mut State, enable: bool, rng: &mut Rng) {
    state.shuffle = enable;
    let Some(cur) = state.index else {
        return;
    };
    if cur >= state.displayed.len() {
        return;
    }
    if enable {
        let upcoming = &mut state.displayed[cur + 1..];
        shuffle_slice(upcoming, rng);
    } else {
        let kept_uids: HashSet<u64> = state.displayed[..=cur].iter().map(|r| r.uid).collect();
        let prefix: Vec<QueueRow> = state.displayed[..=cur].to_vec();
        let upcoming: Vec<QueueRow> = state
            .original
            .iter()
            .filter(|r| !kept_uids.contains(&r.uid))
            .cloned()
            .collect();
        state.displayed = prefix;
        state.displayed.extend(upcoming);
    }
}

fn shuffle_slice<T>(slice: &mut [T], rng: &mut Rng) {
    let n = slice.len();
    for i in (1..n).rev() {
        let j = rng.below(i + 1);
        slice.swap(i, j);
    }
}

/// Advance to the next track: pops `manual` ("Next in queue") FIRST, then `displayed[cur + 1]`.
fn advance_next(state: &mut State) -> bool {
    if let Some(next_manual) = state.manual.pop_front() {
        state.active_manual = Some(next_manual);
        return true;
    }
    state.active_manual = None;
    let Some(cur) = state.index else {
        return false;
    };
    if cur + 1 < state.displayed.len() {
        state.index = Some(cur + 1);
        true
    } else {
        false
    }
}

fn advance_prev(state: &mut State) -> bool {
    if state.active_manual.take().is_some() {
        return state.index.is_some();
    }
    let Some(cur) = state.index else {
        return false;
    };
    if cur > 0 {
        state.index = Some(cur - 1);
        true
    } else {
        false
    }
}

fn maybe_prefetch_radio(
    state: &mut State,
    client: &Arc<YtClient>,
    cmd_tx: &mpsc::UnboundedSender<Command>,
) {
    if !state.autoplay || state.repeat != Repeat::Off || state.radio_fetching {
        return;
    }
    if state.upcoming_context_slice().len() <= 2 {
        spawn_radio(state, client, cmd_tx);
    }
}

fn remember_or(remembered: &HashMap<String, TrackItem>, track: TrackItem) -> TrackItem {
    if row_is_bare(&track) {
        if let Some(known) = remembered.get(&track.track_id) {
            return known.clone();
        }
    }
    track
}

fn plays_as_list(context: &PlayContext) -> bool {
    matches!(
        context.kind.as_str(),
        "album" | "playlist" | "liked" | "artist" | "show" | "radio"
    )
}

fn fill_row(track: &mut TrackItem, meta: &StreamMeta) -> bool {
    let mut changed = false;
    if !meta.title.is_empty() && (track.title.is_empty() || track.title == track.track_id) {
        track.title = meta.title.clone();
        changed = true;
    }
    if !meta.artist.is_empty() && track.artists.is_empty() {
        track.artists = meta.artist.clone();
        changed = true;
    }
    if !meta.cover.is_empty() && track.cover.is_empty() {
        track.cover = meta.cover.clone();
        track.cover_large = meta.cover.clone();
        changed = true;
    }
    if meta.duration_ms > 0 && track.duration_ms == 0 {
        track.duration_ms = meta.duration_ms;
        changed = true;
    }
    changed
}

fn row_is_bare(track: &TrackItem) -> bool {
    track.title.is_empty() || track.title == track.track_id
}

fn spawn_enrichment(
    state: &State,
    client: &Arc<YtClient>,
    cmd_tx: &mpsc::UnboundedSender<Command>,
) {
    let queue_gen = state.queue_gen;
    let bare: Vec<String> = state
        .displayed
        .iter()
        .chain(state.manual.iter())
        .chain(state.active_manual.iter())
        .filter(|r| row_is_bare(&r.track))
        .map(|r| r.track.track_id.clone())
        .take(50)
        .collect();
    if bare.is_empty() {
        return;
    }
    let client = client.clone();
    let cmd_tx = cmd_tx.clone();
    let permits = Arc::new(tokio::sync::Semaphore::new(6));
    tokio::spawn(async move {
        for track_id in bare {
            let client = client.clone();
            let cmd_tx = cmd_tx.clone();
            let permits = permits.clone();
            tokio::spawn(async move {
                let Ok(_permit) = permits.acquire().await else { return };
                let Ok(value) = client.get_video_details(&track_id).await else { return };
                let text = |key: &str| value.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let meta = StreamMeta {
                    title: text("title"),
                    artist: text("artist"),
                    cover: text("cover"),
                    duration_ms: value.get("durationMs").and_then(|x| x.as_i64()).unwrap_or(0),
                };
                if !meta.title.is_empty() {
                    let _ = cmd_tx.send(Command::EnrichRow {
                        queue_gen,
                        track_id,
                        meta,
                    });
                }
            });
        }
    });
}

fn spawn_radio(
    state: &mut State,
    client: &Arc<YtClient>,
    cmd_tx: &mpsc::UnboundedSender<Command>,
) {
    let seed = state
        .current_row()
        .map(|r| r.track.track_id.clone())
        .unwrap_or_default();
    let cont = state.radio_continuation.clone();
    if seed.is_empty() && cont.is_none() {
        return;
    }
    state.radio_fetching = true;
    let queue_gen = state.queue_gen;
    let client = client.clone();
    let cmd_tx = cmd_tx.clone();
    tokio::spawn(async move {
        let res = if let Some(tok) = cont {
            client.get_watch_queue(None, None, true, Some(&tok)).await
        } else {
            client.get_watch_queue(Some(&seed), None, true, None).await
        };
        if let Ok(page) = res {
            let _ = cmd_tx.send(Command::RadioRows {
                queue_gen,
                tracks: page.tracks,
                continuation: page.continuation,
            });
        }
    });
}

fn apply_meta(state: &mut State, meta: StreamMeta) {
    let Some(row) = state.current_row_mut() else {
        return;
    };
    fill_row(&mut row.track, &meta);
    let dur = row.track.duration_ms;
    if dur > 0 {
        state.duration_ms = dur;
        state.snapshot.duration_ms = dur;
    }
}

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

struct LoadDone {
    seq: u64,
    result: Result<LoadedStream, String>,
}

struct LoadedStream {
    data: LoadedData,
    bitrate: u32,
    video_url: String,
    video_quality: i32,
    video_qualities: Vec<VideoQuality>,
    meta: StreamMeta,
}

enum LoadedData {
    File(Vec<u8>),
    Stream {
        url: String,
        content_length: u64,
        send_cdn_headers: bool,
    },
}

#[derive(Clone, Default)]
struct StreamMeta {
    title: String,
    artist: String,
    cover: String,
    duration_ms: i64,
}

fn play_current(
    state: &mut State,
    audio: &Audio,
    config: &PlayerConfig,
    client: Arc<YtClient>,
    load_tx: &mpsc::UnboundedSender<LoadDone>,
) {
    let Some(track) = state.current_row().map(|r| r.track.clone()) else {
        return;
    };
    state.duration_ms = track.duration_ms;
    state.position_ms = 0;
    state.snapshot.buffering = true;
    state.snapshot.error_text.clear();
    state.snapshot.video_url.clear();
    state.snapshot.video_quality = 0;
    state.snapshot.video_qualities.clear();
    audio.stop();
    audio.set_paused(false);
    state.playing = true;
    state.load_seq += 1;
    let seq = state.load_seq;
    let load_tx = load_tx.clone();
    let audio_dir = config
        .cover_dir
        .parent()
        .map(|p| p.join("audio"))
        .unwrap_or_else(|| config.cover_dir.clone());
    tokio::spawn(async move {
        let result = load_track(&client, &track, &audio_dir).await;
        let _ = load_tx.send(LoadDone { seq, result });
    });
}

async fn load_track(
    client: &YtClient,
    track: &TrackItem,
    audio_dir: &std::path::Path,
) -> Result<LoadedStream, String> {
    // 1. Primary fast path: native InnerTube (VISIONOS_0_1 -> ANDROID_KIDS -> IOS_PRODUCER)
    //    for instant (<300ms) bounded Range streaming without yt-dlp.
    let stream = client.get_stream_url(&track.track_id).await;
    let meta = stream
        .as_ref()
        .ok()
        .map(|v| {
            let text = |key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string();
            StreamMeta {
                title: text("title"),
                artist: text("artist"),
                cover: text("cover"),
                duration_ms: v.get("durationMs").and_then(|x| x.as_i64()).unwrap_or(0),
            }
        })
        .unwrap_or_default();
    let bitrate = stream
        .as_ref()
        .ok()
        .and_then(|v| v.get("bitrate").and_then(|x| x.as_u64()))
        .unwrap_or(0) as u32;
    let video_url = stream
        .as_ref()
        .ok()
        .and_then(|v| v.get("videoUrl").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string();
    let video_quality = stream
        .as_ref()
        .ok()
        .and_then(|v| v.get("videoHeight").and_then(|x| x.as_i64()))
        .unwrap_or(0) as i32;
    let video_qualities: Vec<VideoQuality> = stream
        .as_ref()
        .ok()
        .and_then(|v| v.get("videoQualities").and_then(|x| x.as_array()))
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let height = item.get("height").and_then(|x| x.as_i64())? as i32;
                    let url = item.get("url").and_then(|x| x.as_str())?.to_string();
                    let label = item
                        .get("label")
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{height}p"));
                    Some(VideoQuality { height, label, url })
                })
                .collect()
        })
        .unwrap_or_default();

    if let Ok(v) = &stream {
        if let Some(url) = v.get("url").and_then(|x| x.as_str()).filter(|u| !u.is_empty()) {
            let content_length = v.get("contentLength").and_then(|x| x.as_u64()).unwrap_or(0);
            let send_cdn_headers = v
                .get("sendCdnHeaders")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let probe_url = url.to_string();
            let probed = tokio::task::spawn_blocking(move || {
                crate::audio::probe_stream(&probe_url, send_cdn_headers)
            })
            .await;
            if matches!(probed, Ok(Ok(()))) {
                return Ok(LoadedStream {
                    data: LoadedData::Stream {
                        url: url.to_string(),
                        content_length,
                        send_cdn_headers,
                    },
                    bitrate,
                    video_url,
                    video_quality,
                    video_qualities,
                    meta,
                });
            }
        }
    }

    // 2. Last-resort fallback (age-restricted / cipher-only): vendored yt-dlp into app cache dir.
    let safe: String = track
        .track_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let out_path = audio_dir.join(format!("yt_{safe}.m4a"));
    if let Ok(path) = client.download_audio(&track.track_id, &out_path).await {
        if let Ok(bytes) = std::fs::read(&path) {
            let _ = std::fs::remove_file(&path);
            if !bytes.is_empty() {
                return Ok(LoadedStream {
                    data: LoadedData::File(bytes),
                    bitrate,
                    video_url,
                    video_quality,
                    video_qualities,
                    meta,
                });
            }
        }
    }

    Err(stream
        .err()
        .map(|e| e.user_text())
        .unwrap_or_else(|| "No playable audio stream".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(count: usize) -> State {
        let mut state = State {
            snapshot: PlayerSnapshot::default(),
            original: Vec::new(),
            displayed: Vec::new(),
            index: None,
            manual: VecDeque::new(),
            active_manual: None,
            radio_continuation: None,
            radio_fetching: false,
            uid: 0,
            autoplay: true,
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            volume: 1.0,
            shuffle: false,
            repeat: Repeat::Off,
            context: PlayContext::default(),
            load_seq: 0,
            queue_gen: 0,
            remembered: HashMap::new(),
        };
        let mut rng = Rng(42);
        let tracks: Vec<TrackItem> = (0..count)
            .map(|i| TrackItem {
                track_id: format!("v{i}"),
                uri: format!("ytmusic:track:v{i}"),
                ..Default::default()
            })
            .collect();
        set_queue(&mut state, tracks, 0, false, &mut rng);
        state
    }

    #[test]
    fn manual_queue_plays_immediately_after_current() {
        let mut state = state_with(4);
        let uid = state.alloc_uid();
        state.manual.push_back(QueueRow {
            section: QueueSection::Manual,
            uid,
            track: TrackItem {
                track_id: "manual1".into(),
                ..Default::default()
            },
        });
        let proj = state.projected_rows();
        assert_eq!(proj[0].section, QueueSection::Current);
        assert_eq!(proj[0].track.track_id, "v0");
        assert_eq!(proj[1].section, QueueSection::Manual);
        assert_eq!(proj[1].track.track_id, "manual1");
        assert_eq!(proj[2].section, QueueSection::Context);
        assert_eq!(proj[2].track.track_id, "v1");

        assert!(advance_next(&mut state));
        assert_eq!(state.current_row().unwrap().track.track_id, "manual1");
        assert!(advance_next(&mut state));
        assert_eq!(state.current_row().unwrap().track.track_id, "v1");
    }

    #[test]
    fn dual_list_shuffle_restores_original_order_when_disabled() {
        let mut state = state_with(10);
        let mut rng = Rng(12345);
        apply_shuffle(&mut state, true, &mut rng);
        assert_eq!(state.displayed[0].track.track_id, "v0", "current track stays pinned");
        let shuffled_ids: Vec<String> = state.displayed.iter().map(|r| r.track.track_id.clone()).collect();
        assert_ne!(shuffled_ids, (0..10).map(|i| format!("v{i}")).collect::<Vec<_>>());

        apply_shuffle(&mut state, false, &mut rng);
        let restored_ids: Vec<String> = state.displayed.iter().map(|r| r.track.track_id.clone()).collect();
        assert_eq!(restored_ids, (0..10).map(|i| format!("v{i}")).collect::<Vec<_>>());
    }
}
