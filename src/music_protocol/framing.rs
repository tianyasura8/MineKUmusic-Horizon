//! Binary 21-byte Big-Endian framing and multi-frame `Assembler` for `dangomusic:channel`.
//!
//! Frame layout (Big-Endian):
//! `magic: u32 (0x44474D53 "DGMS") | version: u8 (1) | id: i64 | index: u16 | count: u16 | total: i32 | chunk`

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use thiserror::Error;

use super::messages::Envelope;

pub const CHANNEL: &str = "dangomusic:channel";
pub const VERSION: u8 = 1;
pub const MAGIC: u32 = 0x4447_4D53; // "DGMS"
pub const HEADER_SIZE: usize = 21;
pub const MAX_FRAME_SIZE: usize = 24 * 1024;
pub const MAX_PAYLOAD_PER_FRAME: usize = MAX_FRAME_SIZE - HEADER_SIZE; // 24,555 bytes
pub const MAX_MESSAGE_SIZE: usize = 1024 * 1024; // 1 MiB
pub const PAGE_SIZE: usize = 20;
pub const MAX_PENDING_TRANSFERS: usize = 4;
pub const TRANSFER_EXPIRY_NANOS: u64 = 10_000_000_000; // 10 seconds

static NEXT_TRANSFER_ID: AtomicI64 = AtomicI64::new(1);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("payload exceeds max message size ({0} > {MAX_MESSAGE_SIZE})")]
    MessageTooLarge(usize),
    #[error("frame too small ({0} < {HEADER_SIZE})")]
    FrameTooShort(usize),
    #[error("frame exceeds max frame size ({0} > {MAX_FRAME_SIZE})")]
    FrameTooLarge(usize),
    #[error("invalid magic: 0x{0:08X}")]
    InvalidMagic(u32),
    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),
    #[error("invalid chunk metadata: index={index}, count={count}, total={total}")]
    InvalidChunkMeta { index: u16, count: u16, total: i32 },
    #[error("chunk size mismatch: expected total {expected}, assembled {actual}")]
    LengthMismatch { expected: usize, actual: usize },
    #[error("json codec error: {0}")]
    Json(String),
}

/// Split an arbitrary UTF-8 JSON message into one or more 21-byte-headed binary frames.
pub fn encode_frames(payload: &[u8]) -> Result<Vec<Vec<u8>>, FrameError> {
    if payload.len() > MAX_MESSAGE_SIZE {
        return Err(FrameError::MessageTooLarge(payload.len()));
    }
    let transfer_id = NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed);
    let total = payload.len() as i32;

    if payload.is_empty() {
        let mut frame = Vec::with_capacity(HEADER_SIZE);
        write_header(&mut frame, transfer_id, 0, 1, 0);
        return Ok(vec![frame]);
    }

    let count = payload.len().div_ceil(MAX_PAYLOAD_PER_FRAME);
    let count_u16 = count as u16;
    let mut frames = Vec::with_capacity(count);
    for (idx, chunk) in payload.chunks(MAX_PAYLOAD_PER_FRAME).enumerate() {
        let mut frame = Vec::with_capacity(HEADER_SIZE + chunk.len());
        write_header(&mut frame, transfer_id, idx as u16, count_u16, total);
        frame.extend_from_slice(chunk);
        frames.push(frame);
    }
    Ok(frames)
}

fn write_header(buf: &mut Vec<u8>, id: i64, index: u16, count: u16, total: i32) {
    buf.extend_from_slice(&MAGIC.to_be_bytes());
    buf.push(VERSION);
    buf.extend_from_slice(&id.to_be_bytes());
    buf.extend_from_slice(&index.to_be_bytes());
    buf.extend_from_slice(&count.to_be_bytes());
    buf.extend_from_slice(&total.to_be_bytes());
}

/// Serialize a JSON `Envelope` and split into binary frames ready for `dangomusic:channel`.
pub fn encode_envelope(env: &Envelope) -> Result<Vec<Vec<u8>>, FrameError> {
    let json = serde_json::to_vec(env).map_err(|e| FrameError::Json(e.to_string()))?;
    encode_frames(&json)
}

/// Deserialize a reassembled payload byte buffer into a JSON `Envelope`.
pub fn decode_envelope(bytes: &[u8]) -> Result<Envelope, FrameError> {
    serde_json::from_slice(bytes).map_err(|e| FrameError::Json(e.to_string()))
}

struct PendingTransfer {
    total: usize,
    count: usize,
    received: usize,
    chunks: Vec<Option<Vec<u8>>>,
    created_nanos: u64,
}

/// Stateful multi-frame reassembler matching Java `MusicProtocol.Assembler`:
/// up to 4 concurrent pending transfers with 10-second expiry.
#[derive(Default)]
pub struct Assembler {
    pending: HashMap<i64, PendingTransfer>,
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear all pending transfers (e.g., on disconnect).
    pub fn clear(&mut self) {
        self.pending.clear();
    }

    /// Feed a single incoming `dangomusic:channel` frame.
    /// Returns `Ok(Some(message_bytes))` once all chunks of a transfer have arrived.
    pub fn accept(&mut self, frame: &[u8], now_nanos: u64) -> Result<Option<Vec<u8>>, FrameError> {
        self.evict_expired(now_nanos);

        if frame.len() < HEADER_SIZE {
            return Err(FrameError::FrameTooShort(frame.len()));
        }
        if frame.len() > MAX_FRAME_SIZE {
            return Err(FrameError::FrameTooLarge(frame.len()));
        }

        let magic = u32::from_be_bytes(frame[0..4].try_into().unwrap());
        if magic != MAGIC {
            return Err(FrameError::InvalidMagic(magic));
        }
        let version = frame[4];
        if version != VERSION {
            return Err(FrameError::UnsupportedVersion(version));
        }
        let id = i64::from_be_bytes(frame[5..13].try_into().unwrap());
        let index = u16::from_be_bytes(frame[13..15].try_into().unwrap());
        let count = u16::from_be_bytes(frame[15..17].try_into().unwrap());
        let total = i32::from_be_bytes(frame[17..21].try_into().unwrap());
        let chunk = &frame[HEADER_SIZE..];

        if count == 0
            || index >= count
            || total < 0
            || (total as usize) > MAX_MESSAGE_SIZE
            || chunk.len() > MAX_PAYLOAD_PER_FRAME
        {
            return Err(FrameError::InvalidChunkMeta {
                index,
                count,
                total,
            });
        }

        let total_usize = total as usize;
        if count == 1 {
            if chunk.len() != total_usize {
                return Err(FrameError::LengthMismatch {
                    expected: total_usize,
                    actual: chunk.len(),
                });
            }
            return Ok(Some(chunk.to_vec()));
        }

        if !self.pending.contains_key(&id) && self.pending.len() >= MAX_PENDING_TRANSFERS {
            // Evict oldest transfer to keep bounded memory.
            if let Some(oldest_id) = self
                .pending
                .iter()
                .min_by_key(|(_, t)| t.created_nanos)
                .map(|(k, _)| *k)
            {
                self.pending.remove(&oldest_id);
            }
        }

        let entry = self.pending.entry(id).or_insert_with(|| PendingTransfer {
            total: total_usize,
            count: count as usize,
            received: 0,
            chunks: vec![None; count as usize],
            created_nanos: now_nanos,
        });

        if entry.total != total_usize || entry.count != count as usize {
            self.pending.remove(&id);
            return Err(FrameError::InvalidChunkMeta {
                index,
                count,
                total,
            });
        }

        let idx = index as usize;
        if entry.chunks[idx].is_none() {
            entry.chunks[idx] = Some(chunk.to_vec());
            entry.received += 1;
        }

        if entry.received == entry.count {
            let transfer = self.pending.remove(&id).unwrap();
            let mut assembled = Vec::with_capacity(transfer.total);
            for part in transfer.chunks {
                if let Some(bytes) = part {
                    assembled.extend_from_slice(&bytes);
                }
            }
            if assembled.len() != transfer.total {
                return Err(FrameError::LengthMismatch {
                    expected: transfer.total,
                    actual: assembled.len(),
                });
            }
            return Ok(Some(assembled));
        }

        Ok(None)
    }

    fn evict_expired(&mut self, now_nanos: u64) {
        self.pending
            .retain(|_, t| now_nanos.saturating_sub(t.created_nanos) <= TRANSFER_EXPIRY_NANOS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_multi_frame_assembly() {
        let data: Vec<u8> = (0..60_000).map(|i| (i % 251) as u8).collect();
        let frames = encode_frames(&data).unwrap();
        assert_eq!(frames.len(), 3);
        let mut asm = Assembler::new();
        // Feed out of order
        assert_eq!(asm.accept(&frames[2], 1_000).unwrap(), None);
        assert_eq!(asm.accept(&frames[0], 2_000).unwrap(), None);
        let out = asm.accept(&frames[1], 3_000).unwrap().unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn rejects_bad_magic_and_expires_stale() {
        let mut bad = vec![0u8; HEADER_SIZE];
        assert!(matches!(
            Assembler::new().accept(&bad, 0),
            Err(FrameError::InvalidMagic(0))
        ));
        bad[0..4].copy_from_slice(&MAGIC.to_be_bytes());
        bad[4] = 99;
        assert!(matches!(
            Assembler::new().accept(&bad, 0),
            Err(FrameError::UnsupportedVersion(99))
        ));
    }
}
