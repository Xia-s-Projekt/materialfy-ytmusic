//! Catalogue: search, album, artist, show, episode via native Rust InnerTube.

use std::sync::Arc;

use md3_model::{
    AlbumItem, ArtistItem, EpisodeItem, PlaylistItem, SearchBest, SearchTotals, ShowItem,
    TrackDetails, TrackItem,
};

use yt_player::PlayerHandle;

use crate::ServiceError;
use crate::auth::AuthService;
use crate::library::LibraryService;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchKind {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
    Playlists,
    Shows,
    Episodes,
}
impl SearchKind {
    pub fn from_name(name: &str) -> Self {
        match name {
            "tracks" => Self::Tracks,
            "albums" => Self::Albums,
            "artists" => Self::Artists,
            "playlists" => Self::Playlists,
            "shows" => Self::Shows,
            "episodes" => Self::Episodes,
            _ => Self::All,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Playlists => "playlists",
            Self::Shows => "shows",
            Self::Episodes => "episodes",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlbumPage {
    pub info: md3_model::AlbumInfo,
    pub tracks: Vec<TrackItem>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistPage {
    pub info: md3_model::ArtistInfo,
    pub popular: Vec<TrackItem>,
    pub albums: Vec<AlbumItem>,
    pub also_albums: Vec<AlbumItem>,
    pub similar: Vec<ArtistItem>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResults {
    pub tracks: Vec<TrackItem>,
    pub albums: Vec<AlbumItem>,
    pub artists: Vec<ArtistItem>,
    pub playlists: Vec<PlaylistItem>,
    pub shows: Vec<ShowItem>,
    pub episodes: Vec<EpisodeItem>,
    pub totals: SearchTotals,
    pub best: Option<SearchBest>,
}
impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
            && self.shows.is_empty()
            && self.episodes.is_empty()
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShowPage {
    pub info: ShowItem,
    pub episodes: Vec<EpisodeItem>,
    pub total: i64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodePage {
    pub info: EpisodeItem,
    pub show: ShowItem,
    pub more: Vec<EpisodeItem>,
}

pub struct CatalogService {
    auth: Arc<AuthService>,
    library: Arc<LibraryService>,
    player: PlayerHandle,
}

impl CatalogService {
    pub fn new(
        auth: Arc<AuthService>,
        library: Arc<LibraryService>,
        player: PlayerHandle,
    ) -> Arc<Self> {
        Arc::new(Self {
            auth,
            library,
            player,
        })
    }

    pub async fn search(&self, query: &str, kind: SearchKind) -> Result<SearchResults, ServiceError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(SearchResults::default());
        }
        let api = self.auth.api();
        let filter = match kind {
            SearchKind::Tracks => Some("songs"),
            SearchKind::Albums => Some("albums"),
            SearchKind::Artists => Some("artists"),
            SearchKind::Playlists => Some("playlists"),
            SearchKind::Shows => Some("podcasts"),
            SearchKind::Episodes => Some("episodes"),
            SearchKind::All => None,
        };
        let parsed = api.search_parsed(q, filter).await.map_err(ServiceError::from)?;
        crate::data::known::remember(parsed.tracks.iter().cloned());
        Ok(SearchResults {
            tracks: parsed.tracks,
            albums: parsed.albums,
            artists: parsed.artists,
            playlists: parsed.playlists,
            shows: parsed.shows,
            episodes: parsed.episodes,
            totals: parsed.totals,
            best: parsed.best,
        })
    }

    pub async fn album(&self, album_id: &str) -> Result<AlbumPage, ServiceError> {
        let api = self.auth.api();
        let parsed = api.get_album_parsed(album_id).await.map_err(ServiceError::from)?;
        self.library.note_saved(&parsed.info.item.uri, parsed.info.item.saved);
        crate::data::known::remember(parsed.tracks.iter().cloned());
        Ok(AlbumPage {
            info: parsed.info,
            tracks: parsed.tracks,
        })
    }

    pub async fn artist(&self, artist_id: &str) -> Result<ArtistPage, ServiceError> {
        let api = self.auth.api();
        let parsed = api.get_artist_parsed(artist_id).await.map_err(ServiceError::from)?;
        self.library.note_saved(&parsed.info.item.uri, parsed.info.followed);
        crate::data::known::remember(parsed.popular.iter().cloned());
        Ok(ArtistPage {
            info: parsed.info,
            popular: parsed.popular,
            albums: parsed.albums,
            also_albums: vec![],
            similar: parsed.similar,
        })
    }

    pub async fn track(&self, track_id: &str) -> Result<TrackItem, ServiceError> {
        let api = self.auth.api();
        let v = api.get_video_details(track_id).await.map_err(ServiceError::from)?;
        let track = TrackItem {
            track_id: track_id.to_string(),
            title: v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            artists: v.get("artist").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            cover: v.get("cover").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            cover_large: v.get("cover").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            duration_ms: v.get("durationMs").and_then(|x| x.as_i64()).unwrap_or(0),
            available: true,
            uri: format!("ytmusic:track:{track_id}"),
            ..Default::default()
        };
        crate::data::known::remember(std::iter::once(track.clone()));
        Ok(track)
    }

    pub async fn track_details(
        &self,
        track_id: &str,
        _album_id: &str,
    ) -> Result<TrackDetails, ServiceError> {
        let track = self.track(track_id).await?;
        Ok(TrackDetails {
            track,
            popularity: -1,
            ..Default::default()
        })
    }

    pub async fn show(&self, show_id: &str) -> Result<ShowPage, ServiceError> {
        let api = self.auth.api();
        let parsed = api.get_podcast(show_id, 100).await.map_err(ServiceError::from)?;
        let info = ShowItem {
            show_id: show_id.to_string(),
            uri: format!("ytmusic:show:{show_id}"),
            name: parsed.item.title,
            publisher: parsed.item.owner,
            description: parsed.item.description,
            cover: parsed.item.cover.clone(),
            cover_large: parsed.item.cover,
            total_episodes: parsed.tracks.len() as i64,
            ..Default::default()
        };
        let episodes: Vec<EpisodeItem> = parsed
            .tracks
            .into_iter()
            .map(|t| EpisodeItem {
                episode_id: t.track_id.clone(),
                uri: format!("ytmusic:episode:{}", t.track_id),
                title: t.title,
                duration_ms: t.duration_ms,
                explicit: t.explicit,
                cover: t.cover,
                cover_large: t.cover_large,
                show_id: show_id.to_string(),
                show_name: info.name.clone(),
                ..Default::default()
            })
            .collect();
        let total = episodes.len() as i64;
        self.library.note_saved(&info.uri, info.saved);
        Ok(ShowPage {
            info,
            episodes,
            total,
        })
    }

    pub async fn show_episodes(
        &self,
        show_id: &str,
        _offset: u32,
    ) -> Result<Vec<EpisodeItem>, ServiceError> {
        Ok(self.show(show_id).await?.episodes)
    }

    pub async fn episode(&self, episode_id: &str) -> Result<EpisodePage, ServiceError> {
        let t = self.track(episode_id).await?;
        let info = EpisodeItem {
            episode_id: episode_id.to_string(),
            uri: format!("ytmusic:episode:{episode_id}"),
            title: t.title,
            duration_ms: t.duration_ms,
            cover: t.cover,
            cover_large: t.cover_large,
            show_name: t.artists,
            ..Default::default()
        };
        Ok(EpisodePage {
            info,
            show: ShowItem::default(),
            more: vec![],
        })
    }

    pub fn forget(&self) {}
    pub fn player(&self) -> &PlayerHandle {
        &self.player
    }
}
