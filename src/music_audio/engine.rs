//! Playback engine + 30s prefetch cache + 16-band real-time spectrum estimator
//! producing interleaved `i16` stereo chunks for Sunrise/Horizon 26.3's `AudioStreamSource::push`.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;

use super::decoder::DecodedAudio;
use super::dsp::{DspChain, PerSongTuning, SongTuningMemory, TimePitchProcessor};

pub const TARGET_SAMPLE_RATE: u32 = 48_000;

const SPECTRUM_BANDS: usize = 16;
const SPECTRUM_FREQS_HZ: [f32; SPECTRUM_BANDS] = [
    45.0, 75.0, 110.0, 160.0, 230.0, 330.0, 480.0, 680.0,
    980.0, 1400.0, 2000.0, 2900.0, 4200.0, 6000.0, 8800.0, 13000.0,
];

/// Bounded in-memory prefetch cache (up to 4 decoded tracks for seamless server transitions).
#[derive(Default)]
pub struct PrefetchCache {
    entries: HashMap<String, Arc<DecodedAudio>>,
    order: Vec<String>,
    max_entries: usize,
}

impl PrefetchCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn insert(&mut self, key: String, audio: Arc<DecodedAudio>) {
        if !self.entries.contains_key(&key) {
            if self.order.len() >= self.max_entries {
                if let Some(oldest) = self.order.first().cloned() {
                    self.order.remove(0);
                    self.entries.remove(&oldest);
                }
            }
            self.order.push(key.clone());
        }
        self.entries.insert(key, audio);
    }

    pub fn get(&self, key: &str) -> Option<Arc<DecodedAudio>> {
        self.entries.get(key).cloned()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEngineState {
    Stopped,
    Playing,
    Paused,
    Ended,
}

/// Lightweight 16-band Goertzel spectrum meter updated per rendered audio block.
struct SpectrumMeter {
    coeffs: [f32; SPECTRUM_BANDS],
    bars: [f32; SPECTRUM_BANDS],
    mono_ring: Vec<f32>,
}

impl SpectrumMeter {
    fn new(sample_rate: u32) -> Self {
        let mut coeffs = [0.0_f32; SPECTRUM_BANDS];
        for (i, &freq) in SPECTRUM_FREQS_HZ.iter().enumerate() {
            let omega = 2.0 * PI * freq / (sample_rate as f32);
            coeffs[i] = 2.0 * omega.cos();
        }
        Self {
            coeffs,
            bars: [0.0; SPECTRUM_BANDS],
            mono_ring: Vec::with_capacity(256),
        }
    }

    fn reset(&mut self) {
        self.bars = [0.0; SPECTRUM_BANDS];
        self.mono_ring.clear();
    }

    fn feed_block(&mut self, interleaved_i16: &[i16]) {
        self.mono_ring.clear();
        let step = (interleaved_i16.len() / 2 / 256).max(1);
        let mut idx = 0;
        while idx + 1 < interleaved_i16.len() && self.mono_ring.len() < 256 {
            let l = interleaved_i16[idx] as f32 / 32768.0;
            let r = interleaved_i16[idx + 1] as f32 / 32768.0;
            self.mono_ring.push((l + r) * 0.5);
            idx += step * 2;
        }
        let n = self.mono_ring.len();
        if n < 32 {
            self.decay();
            return;
        }
        let norm = n as f32;
        for b in 0..SPECTRUM_BANDS {
            let coeff = self.coeffs[b];
            let mut s1 = 0.0_f32;
            let mut s2 = 0.0_f32;
            for &x in &self.mono_ring {
                let s0 = x + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
            let mag = (power.sqrt() / (norm * 0.35)).clamp(0.0, 1.0);
            let visual = mag.powf(0.65);
            if visual > self.bars[b] {
                self.bars[b] = self.bars[b] * 0.45 + visual * 0.55;
            } else {
                self.bars[b] = self.bars[b] * 0.82 + visual * 0.18;
            }
        }
    }

    fn decay(&mut self) {
        for bar in &mut self.bars {
            *bar *= 0.82;
            if *bar < 0.01 {
                *bar = 0.0;
            }
        }
    }
}

/// Thread-safe playback state machine generating DSP-processed `i16` stereo PCM blocks.
pub struct AudioEngine {
    pub state: AudioEngineState,
    pub dsp: DspChain,
    pub tuning_memory: SongTuningMemory,
    pub prefetch: PrefetchCache,
    current_key: Option<String>,
    current: Option<Arc<DecodedAudio>>,
    cursor_frame: f64,
    spectrum: SpectrumMeter,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            state: AudioEngineState::Stopped,
            dsp: DspChain::new(TARGET_SAMPLE_RATE),
            tuning_memory: SongTuningMemory::default(),
            prefetch: PrefetchCache::new(4),
            current_key: None,
            current: None,
            cursor_frame: 0.0,
            spectrum: SpectrumMeter::new(TARGET_SAMPLE_RATE),
        }
    }

    /// Load a decoded track, optionally applying its remembered per-song speed/pitch tuning
    /// (disabled during server-channel synchronized playback).
    pub fn load_track(
        &mut self,
        song_key: String,
        audio: Arc<DecodedAudio>,
        start_pos_ms: u64,
        apply_personal_tuning: bool,
    ) {
        self.dsp.reset_state();
        self.spectrum.reset();
        self.dsp.time_pitch.tuning = if apply_personal_tuning {
            self.tuning_memory.get(&song_key)
        } else {
            PerSongTuning::default()
        };
        self.current_key = Some(song_key);
        self.cursor_frame = ((start_pos_ms as f64) * (audio.sample_rate as f64)) / 1000.0;
        self.current = Some(audio);
        self.state = AudioEngineState::Playing;
    }

    pub fn set_tuning(&mut self, tuning: PerSongTuning, persist_for_current: bool) {
        self.dsp.time_pitch.tuning = tuning;
        if persist_for_current {
            if let Some(key) = &self.current_key {
                self.tuning_memory.set(key.clone(), tuning);
            }
        }
    }

    pub fn pause(&mut self) {
        if self.state == AudioEngineState::Playing {
            self.state = AudioEngineState::Paused;
            self.spectrum.decay();
        }
    }

    pub fn resume(&mut self) {
        if self.state == AudioEngineState::Paused {
            self.state = AudioEngineState::Playing;
        }
    }

    pub fn stop(&mut self) {
        self.state = AudioEngineState::Stopped;
        self.current = None;
        self.current_key = None;
        self.cursor_frame = 0.0;
        self.dsp.reset_state();
        self.spectrum.reset();
    }

    pub fn seek_ms(&mut self, pos_ms: u64) {
        if let Some(audio) = &self.current {
            let max_f = audio.total_frames().saturating_sub(1) as f64;
            let target = ((pos_ms as f64) * (audio.sample_rate as f64)) / 1000.0;
            self.cursor_frame = target.clamp(0.0, max_f);
            if self.state == AudioEngineState::Ended {
                self.state = AudioEngineState::Playing;
            }
        }
    }

    pub fn position_ms(&self) -> u64 {
        let Some(audio) = &self.current else {
            return 0;
        };
        ((self.cursor_frame * 1000.0) / (audio.sample_rate.max(1) as f64)) as u64
    }

    pub fn duration_ms(&self) -> u64 {
        self.current.as_ref().map(|a| a.duration_ms()).unwrap_or(0)
    }

    pub fn is_actively_playing(&self) -> bool {
        self.state == AudioEngineState::Playing && self.current.is_some()
    }

    pub fn spectrum_bars(&self) -> [f32; 16] {
        self.spectrum.bars
    }

    pub fn take_ended_flag(&mut self) -> bool {
        if self.state == AudioEngineState::Ended {
            self.state = AudioEngineState::Stopped;
            self.spectrum.reset();
            true
        } else {
            false
        }
    }

    /// Render up to `frames` stereo frames (2 * frames `i16` samples) through the DSP chain.
    /// Returns the number of stereo frames written into `out`.
    pub fn render_pcm_i16(&mut self, frames: usize, out: &mut Vec<i16>) -> usize {
        out.clear();
        if self.state != AudioEngineState::Playing {
            self.spectrum.decay();
            return 0;
        }
        let Some(audio) = &self.current else {
            self.spectrum.decay();
            return 0;
        };
        let total = audio.total_frames() as f64;
        if total <= 1.0 {
            self.state = AudioEngineState::Ended;
            self.spectrum.reset();
            return 0;
        }

        let stride = self.dsp.time_pitch.stride();
        out.reserve(frames * 2);
        let mut produced = 0;

        for _ in 0..frames {
            if self.cursor_frame >= total - 1.0 {
                self.state = AudioEngineState::Ended;
                break;
            }
            let (l, r) = TimePitchProcessor::sample_at(&audio.interleaved_stereo, self.cursor_frame);
            let (sl, sr) = self.dsp.process_to_i16(l, r);
            out.push(sl);
            out.push(sr);
            self.cursor_frame += stride;
            produced += 1;
        }
        if produced > 0 {
            self.spectrum.feed_block(out);
        }
        produced
    }
}
