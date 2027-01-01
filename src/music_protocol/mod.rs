//! Protocol framing, SongRef identity, JSON envelope codecs (17 C2S / 12 S2C),
//! and CDN/Fake-IP download validator for MineKUmusic (`dangomusic:channel`).

pub mod download;
pub mod framing;
pub mod messages;
pub mod song_ref;

pub use download::{AudioDownloadError, DownloadedAudio, ServerAudioDownload, UrlValidation};
pub use framing::{
    Assembler, CHANNEL, FrameError, HEADER_SIZE, MAGIC, MAX_FRAME_SIZE, MAX_MESSAGE_SIZE,
    MAX_PAYLOAD_PER_FRAME, MAX_PENDING_TRANSFERS, PAGE_SIZE, TRANSFER_EXPIRY_NANOS, VERSION,
    decode_envelope, encode_envelope, encode_frames,
};
pub use messages::{
    AccountSlotInfo, AudioDelivery, C2SMessage, Envelope, FeeQuote, HistoryEntry, MusicTrackMeta,
    QueueEntry, RequestStatus, S2CMessage, SearchResultItem, ServerCapabilities, ServerSnapshot,
    VoteSkipState, WelcomeInfo,
};
pub use song_ref::{MusicSourceKind, SongRef, SongRefError, sha256};
