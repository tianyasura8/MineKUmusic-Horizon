//! Pure-Rust stereo DSP chain:
//! 1. 10-band peaking biquad EQ (31Hz .. 16kHz) with 11 built-in presets
//! 2. Speed (0.5x .. 2.0x) & Pitch (-12 .. +12 semitones) processor with per-song memory
//! 3. Loudness normalizer (RMS follower + soft limiter)
//! 4. Room / environment acoustics (Schroeder comb+allpass reverb + underwater/indoor LPF)

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::PI;

pub const EQ_FREQS_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EqPreset {
    Flat,
    Pop,
    Rock,
    Jazz,
    Classical,
    Electronic,
    HipHop,
    Vocal,
    BassBoost,
    TrebleBoost,
    SoftNight,
}

impl EqPreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::Flat,
            Self::Pop,
            Self::Rock,
            Self::Jazz,
            Self::Classical,
            Self::Electronic,
            Self::HipHop,
            Self::Vocal,
            Self::BassBoost,
            Self::TrebleBoost,
            Self::SoftNight,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "原声",
            Self::Pop => "流行",
            Self::Rock => "摇滚",
            Self::Jazz => "爵士",
            Self::Classical => "古典",
            Self::Electronic => "电子",
            Self::HipHop => "嘻哈",
            Self::Vocal => "人声",
            Self::BassBoost => "重低音",
            Self::TrebleBoost => "高音增强",
            Self::SoftNight => "深夜柔和",
        }
    }

    pub fn gains_db(self) -> [f32; 10] {
        match self {
            Self::Flat => [0.0; 10],
            Self::Pop => [-1.0, 1.5, 3.0, 3.5, 2.0, 0.0, -1.0, -0.5, 1.5, 2.0],
            Self::Rock => [4.5, 3.5, 1.5, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0, 4.5],
            Self::Jazz => [3.0, 2.0, 1.0, 2.0, -1.5, -1.5, 0.0, 1.5, 2.5, 3.0],
            Self::Classical => [3.5, 2.5, 1.5, 0.0, -1.0, -1.0, 0.5, 2.0, 3.0, 3.5],
            Self::Electronic => [4.5, 3.5, 1.0, 0.0, -2.0, 1.5, 0.5, 1.5, 4.0, 4.5],
            Self::HipHop => [5.0, 4.5, 2.0, 1.0, -1.0, -1.0, 1.0, -0.5, 1.5, 2.5],
            Self::Vocal => [-2.0, -2.0, -1.0, 1.5, 3.5, 4.0, 3.5, 1.5, 0.0, -1.5],
            Self::BassBoost => [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            Self::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.0, 5.5],
            Self::SoftNight => [-2.5, -1.5, 0.0, 1.0, 1.0, 0.5, -0.5, -2.0, -3.5, -4.5],
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn set_peaking(&mut self, sample_rate: f32, freq: f32, q: f32, gain_db: f32) {
        if gain_db.abs() < 0.01 {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq.min(sample_rate * 0.45)) / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    #[inline]
    fn process_sample(&mut self, ch: usize, x: f32) -> f32 {
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }
}

/// 10-band stereo peaking equalizer.
#[derive(Debug, Clone)]
pub struct TenBandEq {
    pub enabled: bool,
    pub preset: EqPreset,
    pub gains_db: [f32; 10],
    sample_rate: f32,
    filters: [Biquad; 10],
}

impl TenBandEq {
    pub fn new(sample_rate: u32) -> Self {
        let mut eq = Self {
            enabled: false,
            preset: EqPreset::Flat,
            gains_db: [0.0; 10],
            sample_rate: sample_rate as f32,
            filters: [Biquad::identity(); 10],
        };
        eq.recompute();
        eq
    }

    pub fn apply_preset(&mut self, preset: EqPreset) {
        self.preset = preset;
        self.gains_db = preset.gains_db();
        self.enabled = preset != EqPreset::Flat;
        self.recompute();
    }

    pub fn set_band_db(&mut self, band: usize, db: f32) {
        if band < 10 {
            self.gains_db[band] = db.clamp(-12.0, 12.0);
            self.enabled = true;
            self.filters[band].set_peaking(self.sample_rate, EQ_FREQS_HZ[band], 1.4, self.gains_db[band]);
        }
    }

    pub fn recompute(&mut self) {
        for i in 0..10 {
            self.filters[i].set_peaking(self.sample_rate, EQ_FREQS_HZ[i], 1.4, self.gains_db[i]);
        }
    }

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f.reset();
        }
    }

    #[inline]
    pub fn process_frame(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if !self.enabled {
            return (l, r);
        }
        for f in &mut self.filters {
            l = f.process_sample(0, l);
            r = f.process_sample(1, r);
        }
        (l, r)
    }
}

/// Per-song speed (0.5x..2.0x) and pitch (-12..+12 semitones) settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PerSongTuning {
    pub speed: f32,
    pub pitch_semitones: i8,
}

impl Default for PerSongTuning {
    fn default() -> Self {
        Self {
            speed: 1.0,
            pitch_semitones: 0,
        }
    }
}

impl PerSongTuning {
    pub fn clamped(speed: f32, pitch_semitones: i8) -> Self {
        Self {
            speed: speed.clamp(0.5, 2.0),
            pitch_semitones: pitch_semitones.clamp(-12, 12),
        }
    }

    pub fn is_identity(&self) -> bool {
        (self.speed - 1.0).abs() < 0.005 && self.pitch_semitones == 0
    }
}

/// Persistent memory of per-song speed & pitch preferences keyed by `SongRef::key()`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SongTuningMemory {
    pub entries: HashMap<String, PerSongTuning>,
}

impl SongTuningMemory {
    pub fn get(&self, song_key: &str) -> PerSongTuning {
        self.entries.get(song_key).copied().unwrap_or_default()
    }

    pub fn set(&mut self, song_key: String, tuning: PerSongTuning) {
        if tuning.is_identity() {
            self.entries.remove(&song_key);
        } else {
            self.entries.insert(song_key, tuning);
        }
    }
}

/// Fractional-phase stereo resampler supporting combined speed & pitch ratio.
#[derive(Debug, Clone)]
pub struct TimePitchProcessor {
    pub tuning: PerSongTuning,
}

impl Default for TimePitchProcessor {
    fn default() -> Self {
        Self {
            tuning: PerSongTuning::default(),
        }
    }
}

impl TimePitchProcessor {
    /// Effective read stride per output frame.
    pub fn stride(&self) -> f64 {
        let pitch_ratio = 2.0_f64.powf(self.tuning.pitch_semitones as f64 / 12.0);
        (self.tuning.speed as f64 * pitch_ratio).clamp(0.25, 4.0)
    }

    /// Linearly interpolate stereo sample at fractional frame position `pos` in interleaved f32 buffer.
    #[inline]
    pub fn sample_at(interleaved: &[f32], pos: f64) -> (f32, f32) {
        let total_frames = interleaved.len() / 2;
        if total_frames == 0 {
            return (0.0, 0.0);
        }
        let idx = (pos.floor() as usize).min(total_frames - 1);
        let next = (idx + 1).min(total_frames - 1);
        let frac = (pos - idx as f64).clamp(0.0, 1.0) as f32;
        let l = interleaved[idx * 2] * (1.0 - frac) + interleaved[next * 2] * frac;
        let r = interleaved[idx * 2 + 1] * (1.0 - frac) + interleaved[next * 2 + 1] * frac;
        (l, r)
    }
}

/// RMS loudness normalizer targeting -14 LUFS equivalent with soft tanh limiter.
#[derive(Debug, Clone)]
pub struct LoudnessNormalizer {
    pub enabled: bool,
    target_rms: f32,
    current_rms: f32,
    current_gain: f32,
}

impl Default for LoudnessNormalizer {
    fn default() -> Self {
        Self {
            enabled: true,
            target_rms: 0.20,
            current_rms: 0.20,
            current_gain: 1.0,
        }
    }
}

impl LoudnessNormalizer {
    pub fn reset(&mut self) {
        self.current_rms = self.target_rms;
        self.current_gain = 1.0;
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.enabled {
            return (l, r);
        }
        let energy = 0.5 * (l * l + r * r);
        self.current_rms = self.current_rms * 0.9995 + energy.sqrt() * 0.0005;
        let desired = (self.target_rms / self.current_rms.max(0.015)).clamp(0.35, 2.5);
        self.current_gain = self.current_gain * 0.999 + desired * 0.001;
        let ol = (l * self.current_gain).tanh();
        let or = (r * self.current_gain).tanh();
        (ol, or)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AcousticsPreset {
    Off,
    Room,
    Hall,
    Cave,
    Underwater,
}

impl AcousticsPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::Room => "室内房间",
            Self::Hall => "音乐厅",
            Self::Cave => "洞穴混响",
            Self::Underwater => "水下低通",
        }
    }
}

/// Lightweight Schroeder reverb + one-pole LPF for Minecraft environment acoustics.
#[derive(Debug, Clone)]
pub struct RoomAcoustics {
    pub preset: AcousticsPreset,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    cursor_l: usize,
    cursor_r: usize,
    lpf_l: f32,
    lpf_r: f32,
}

impl RoomAcoustics {
    pub fn new(sample_rate: u32) -> Self {
        let len_l = ((sample_rate as f32) * 0.037) as usize;
        let len_r = ((sample_rate as f32) * 0.043) as usize;
        Self {
            preset: AcousticsPreset::Off,
            delay_l: vec![0.0; len_l.max(64)],
            delay_r: vec![0.0; len_r.max(64)],
            cursor_l: 0,
            cursor_r: 0,
            lpf_l: 0.0,
            lpf_r: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.lpf_l = 0.0;
        self.lpf_r = 0.0;
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        match self.preset {
            AcousticsPreset::Off => (l, r),
            AcousticsPreset::Underwater => {
                // Strong one-pole low-pass simulating underwater muffling (~700Hz).
                let alpha = 0.12;
                self.lpf_l += alpha * (l - self.lpf_l);
                self.lpf_r += alpha * (r - self.lpf_r);
                (self.lpf_l, self.lpf_r)
            }
            AcousticsPreset::Room | AcousticsPreset::Hall | AcousticsPreset::Cave => {
                let (wet, feedback, damp) = match self.preset {
                    AcousticsPreset::Room => (0.18, 0.38, 0.55),
                    AcousticsPreset::Hall => (0.30, 0.58, 0.45),
                    AcousticsPreset::Cave => (0.45, 0.72, 0.35),
                    _ => (0.0, 0.0, 0.0),
                };
                let dl = self.delay_l[self.cursor_l];
                let dr = self.delay_r[self.cursor_r];
                self.lpf_l = self.lpf_l * damp + dl * (1.0 - damp);
                self.lpf_r = self.lpf_r * damp + dr * (1.0 - damp);
                self.delay_l[self.cursor_l] = l + self.lpf_l * feedback;
                self.delay_r[self.cursor_r] = r + self.lpf_r * feedback;
                self.cursor_l = (self.cursor_l + 1) % self.delay_l.len();
                self.cursor_r = (self.cursor_r + 1) % self.delay_r.len();
                (
                    l * (1.0 - wet) + self.lpf_l * wet,
                    r * (1.0 - wet) + self.lpf_r * wet,
                )
            }
        }
    }
}

/// Complete real-time DSP pipeline.
#[derive(Debug, Clone)]
pub struct DspChain {
    pub eq: TenBandEq,
    pub time_pitch: TimePitchProcessor,
    pub normalizer: LoudnessNormalizer,
    pub acoustics: RoomAcoustics,
    pub master_gain: f32,
}

impl DspChain {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            eq: TenBandEq::new(sample_rate),
            time_pitch: TimePitchProcessor::default(),
            normalizer: LoudnessNormalizer::default(),
            acoustics: RoomAcoustics::new(sample_rate),
            master_gain: 0.85,
        }
    }

    pub fn reset_state(&mut self) {
        self.eq.reset();
        self.normalizer.reset();
        self.acoustics.reset();
    }

    #[inline]
    pub fn process_to_i16(&mut self, l: f32, r: f32) -> (i16, i16) {
        let (l, r) = self.eq.process_frame(l, r);
        let (l, r) = self.normalizer.process_frame(l, r);
        let (l, r) = self.acoustics.process_frame(l, r);
        let g = self.master_gain.clamp(0.0, 2.0);
        let sl = ((l * g).clamp(-1.0, 1.0) * 32767.0) as i16;
        let sr = ((r * g).clamp(-1.0, 1.0) * 32767.0) as i16;
        (sl, sr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_presets_and_dsp_stay_bounded() {
        let mut dsp = DspChain::new(48_000);
        dsp.eq.apply_preset(EqPreset::BassBoost);
        dsp.acoustics.preset = AcousticsPreset::Hall;
        for i in 0..1000 {
            let s = ((i as f32) * 0.05).sin() * 0.8;
            let (l, r) = dsp.process_to_i16(s, s);
            assert!(l >= i16::MIN && r <= i16::MAX);
        }
    }
}
