//! Shared music domain types across NetEase, QQ, and Kugou providers.

use crate::music_protocol::{MusicSourceKind, SongRef};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("network error: {0}")]
    Network(String),
    #[error("API error ({code}): {message}")]
    Api { code: i64, message: String },
    #[error("invalid response: {0}")]
    Parse(String),
    #[error("track requires VIP or login")]
    VipRequired,
    #[error("operation unsupported by source {0:?}")]
    Unsupported(MusicSourceKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    Standard,
    Higher,
    ExHigh,
    Lossless,
    HiRes,
}

impl AudioQuality {
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "标准 128k",
            Self::Higher => "较高 192k",
            Self::ExHigh => "极高 320k",
            Self::Lossless => "无损 FLAC",
            Self::HiRes => "Hi-Res",
        }
    }

    pub fn netease_level(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Higher => "higher",
            Self::ExHigh => "exhigh",
            Self::Lossless => "lossless",
            Self::HiRes => "hires",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Standard,
            Self::Higher,
            Self::ExHigh,
            Self::Lossless,
            Self::HiRes,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackItem {
    pub song: SongRef,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: String,
    pub album_id: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
    pub vip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalPlaylist {
    pub id: String,
    pub source: MusicSourceKind,
    pub name: String,
    pub creator: String,
    pub cover_url: Option<String>,
    pub track_count: u32,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtistDetail {
    pub id: String,
    pub source: MusicSourceKind,
    pub name: String,
    pub avatar_url: Option<String>,
    pub bio: String,
    pub top_tracks: Vec<TrackItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbumDetail {
    pub id: String,
    pub source: MusicSourceKind,
    pub name: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub publish_year: Option<String>,
    pub tracks: Vec<TrackItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioUrlResult {
    pub url: String,
    pub format: String,
    pub bitrate_kbps: u32,
    pub quality: AudioQuality,
}
