//! Multi-source personal music clients (NetEase, QQ, Kugou), isolated per-source
//! credential storage, QR login flows, and karaoke lyrics (YRC / QRC / KRC / LRC).

pub mod credentials;
pub mod lyrics;
pub mod models;
pub mod providers;

pub use credentials::{AccountProfile, CredentialStore, QrLoginSession, QrPollStatus};
pub use lyrics::{LyricDocument, LyricLine, LyricWord, parse_lyrics};
pub use models::{
    AlbumDetail, ArtistDetail, AudioQuality, AudioUrlResult, PersonalPlaylist, SourceError,
    TrackItem,
};
pub use providers::{KugouClient, MusicProvider, NeteaseClient, QqClient, SourceRegistry};
