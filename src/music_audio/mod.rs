//! Pure-Rust audio decoding (`symphonia` MP3/FLAC/Ogg/Vorbis/WAV), 30s prefetch cache,
//! and real-time DSP pipeline (10-band EQ + 11 presets, 0.5x-2.0x speed, +-12 semitone pitch,
//! per-song tuning memory, loudness normalization, room/environment acoustics).

pub mod decoder;
pub mod dsp;
pub mod engine;

pub use decoder::{DecodeError, DecodedAudio, decode_bytes_to_stereo_f32};
pub use dsp::{
    AcousticsPreset, DspChain, EQ_FREQS_HZ, EqPreset, LoudnessNormalizer, PerSongTuning,
    RoomAcoustics, SongTuningMemory, TenBandEq, TimePitchProcessor,
};
pub use engine::{AudioEngine, AudioEngineState, PrefetchCache, TARGET_SAMPLE_RATE};
