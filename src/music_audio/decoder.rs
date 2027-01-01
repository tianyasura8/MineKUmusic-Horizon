//! `symphonia`-backed pure-Rust decoder for MP3, FLAC, Ogg Vorbis, and WAV
//! outputting normalized stereo f32 PCM resampled to `TARGET_SAMPLE_RATE`.

use std::io::Cursor;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("unsupported or corrupt audio container: {0}")]
    Probe(String),
    #[error("no supported audio track found")]
    NoAudioTrack,
    #[error("decoder initialization failed: {0}")]
    DecoderInit(String),
    #[error("decoded buffer is empty")]
    EmptyAudio,
}

/// Decoded interleaved stereo f32 audio at `sample_rate` Hz.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub interleaved_stereo: Vec<f32>,
}

impl DecodedAudio {
    pub fn total_frames(&self) -> usize {
        self.interleaved_stereo.len() / 2
    }

    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.total_frames() as u64 * 1000) / self.sample_rate as u64
    }
}

/// Decode encoded audio bytes (MP3, FLAC, OGG/Vorbis, WAV) into interleaved stereo f32 PCM,
/// resampling linearly to `target_rate` if the source rate differs.
pub fn decode_bytes_to_stereo_f32(
    bytes: Vec<u8>,
    ext_hint: Option<&str>,
    target_rate: u32,
) -> Result<DecodedAudio, DecodeError> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext_hint {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::Probe(e.to_string()))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or(DecodeError::NoAudioTrack)?
        .clone();
    let track_id = track.id;
    let src_rate = track.codec_params.sample_rate.unwrap_or(target_rate);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| DecodeError::DecoderInit(e.to_string()))?;

    let mut stereo_raw: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(_)) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let frames = decoded.capacity() as u64;
        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(frames, spec));
        buf.copy_interleaved_ref(decoded);
        let samples = buf.samples();

        if ch == 1 {
            stereo_raw.reserve(samples.len() * 2);
            for &s in samples {
                stereo_raw.push(s);
                stereo_raw.push(s);
            }
        } else {
            stereo_raw.reserve((samples.len() / ch) * 2);
            for frame in samples.chunks_exact(ch) {
                stereo_raw.push(frame[0]);
                stereo_raw.push(frame[1]);
            }
        }
    }

    if stereo_raw.is_empty() {
        return Err(DecodeError::EmptyAudio);
    }

    let final_pcm = if src_rate != target_rate && src_rate > 0 {
        resample_stereo_linear(&stereo_raw, src_rate, target_rate)
    } else {
        stereo_raw
    };

    Ok(DecodedAudio {
        sample_rate: target_rate,
        interleaved_stereo: final_pcm,
    })
}

fn resample_stereo_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let in_frames = input.len() / 2;
    if in_frames == 0 {
        return Vec::new();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_frames = ((in_frames as f64) / ratio).ceil() as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(in_frames - 1);
        let next = (idx + 1).min(in_frames - 1);
        let frac = (pos - idx as f64) as f32;
        let l = input[idx * 2] * (1.0 - frac) + input[next * 2] * frac;
        let r = input[idx * 2 + 1] * (1.0 - frac) + input[next * 2 + 1] * frac;
        out.push(l);
        out.push(r);
    }
    out
}
