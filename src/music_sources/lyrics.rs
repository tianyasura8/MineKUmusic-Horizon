//! Karaoke & timed lyric parser supporting:
//! - Standard LRC (`[mm:ss.xx]text`)
//! - NetEase YRC (`[line_start,line_dur](word_start,word_dur,0)word`)
//! - QQ QRC (`[line_start,line_dur]word(word_start,word_dur)`)
//! - Kugou KRC (XOR-decrypted + zlib-inflated `<word_offset,word_dur,0>word`)
//! - Optional translated lyric track merged by timestamp proximity.

use std::io::Read;
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};

const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricWord {
    pub text: String,
    pub start_ms: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
    pub translation: Option<String>,
    pub words: Vec<LyricWord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LyricDocument {
    pub lines: Vec<LyricLine>,
    pub is_karaoke: bool,
}

impl LyricDocument {
    /// Locate active line index for a given playback position in milliseconds.
    pub fn active_line_index(&self, position_ms: u64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let idx = self
            .lines
            .partition_point(|l| l.start_ms <= position_ms)
            .saturating_sub(1);
        if self.lines[idx].start_ms <= position_ms {
            Some(idx)
        } else {
            None
        }
    }

    /// Compute normalized 0.0..=1.0 karaoke fill progress for the active line.
    pub fn line_progress(&self, idx: usize, position_ms: u64) -> f32 {
        let Some(line) = self.lines.get(idx) else {
            return 0.0;
        };
        if position_ms <= line.start_ms {
            return 0.0;
        }
        let dur = if line.duration_ms > 0 {
            line.duration_ms
        } else if let Some(next) = self.lines.get(idx + 1) {
            next.start_ms.saturating_sub(line.start_ms).max(500)
        } else {
            4000
        };
        ((position_ms - line.start_ms) as f32 / dur as f32).clamp(0.0, 1.0)
    }

    /// Merge translated LRC lines into primary lyric lines by closest start timestamp (<= 250ms).
    pub fn merge_translation(&mut self, translated_raw: &str) {
        let trans = parse_lrc(translated_raw);
        for tline in trans.lines {
            if let Some(best) = self
                .lines
                .iter_mut()
                .min_by_key(|l| l.start_ms.abs_diff(tline.start_ms))
            {
                if best.start_ms.abs_diff(tline.start_ms) <= 250 {
                    best.translation = Some(tline.text);
                }
            }
        }
    }
}

/// Auto-detect YRC, QRC, KRC text, or LRC and optionally merge translations.
pub fn parse_lyrics(primary: &str, translated: Option<&str>) -> LyricDocument {
    let mut doc = if primary.contains("](") && primary.lines().any(|l| l.starts_with('[') && l.contains(',')) {
        parse_yrc(primary)
    } else if primary.lines().any(|l| l.starts_with('[') && l.contains('<') && l.contains('>')) {
        parse_krc_text(primary)
    } else if primary.lines().any(|l| l.starts_with('[') && l.contains(',') && l.contains('(')) {
        parse_qrc(primary)
    } else {
        parse_lrc(primary)
    };

    if let Some(tr) = translated {
        if !tr.trim().is_empty() {
            doc.merge_translation(tr);
        }
    }
    doc
}

/// Decrypt binary Kugou KRC (`krc1` magic + 16-byte XOR key + zlib deflate) into KRC text.
pub fn decode_krc_bytes(raw: &[u8]) -> Option<String> {
    if raw.len() <= 4 || &raw[0..4] != b"krc1" {
        return None;
    }
    let xored: Vec<u8> = raw[4..]
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ KRC_KEY[i % KRC_KEY.len()])
        .collect();
    let mut decoder = ZlibDecoder::new(&xored[..]);
    let mut text = String::new();
    decoder.read_to_string(&mut text).ok()?;
    Some(text)
}

pub fn parse_lrc(raw: &str) -> LyricDocument {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
            }
            rest = &rest[end + 1..];
        }
        let text = rest.trim();
        if text.is_empty() || timestamps.is_empty() {
            continue;
        }
        for start_ms in timestamps {
            lines.push(LyricLine {
                start_ms,
                duration_ms: 0,
                text: text.to_owned(),
                translation: None,
                words: Vec::new(),
            });
        }
    }
    lines.sort_by_key(|l| l.start_ms);
    LyricDocument {
        lines,
        is_karaoke: false,
    }
}

pub fn parse_yrc(raw: &str) -> LyricDocument {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some((header, body)) = rest.split_once(']') else {
            continue;
        };
        let Some((s_str, d_str)) = header.split_once(',') else {
            continue;
        };
        let (Ok(start_ms), Ok(duration_ms)) = (s_str.parse::<u64>(), d_str.parse::<u64>()) else {
            continue;
        };

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut cursor = body;
        while let Some(open) = cursor.find('(') {
            let Some(close) = cursor[open..].find(')') else {
                break;
            };
            let meta = &cursor[open + 1..open + close];
            let after = &cursor[open + close + 1..];
            let next_open = after.find('(').unwrap_or(after.len());
            let word_text = &after[..next_open];
            let mut parts = meta.split(',');
            if let (Some(ws), Some(wd)) = (parts.next(), parts.next()) {
                if let (Ok(w_start), Ok(w_dur)) = (ws.parse::<u64>(), wd.parse::<u64>()) {
                    words.push(LyricWord {
                        text: word_text.to_owned(),
                        start_ms: w_start,
                        duration_ms: w_dur,
                    });
                    full_text.push_str(word_text);
                }
            }
            cursor = &after[next_open..];
        }
        if !full_text.trim().is_empty() {
            lines.push(LyricLine {
                start_ms,
                duration_ms,
                text: full_text,
                translation: None,
                words,
            });
        }
    }
    lines.sort_by_key(|l| l.start_ms);
    LyricDocument {
        is_karaoke: !lines.is_empty(),
        lines,
    }
}

pub fn parse_qrc(raw: &str) -> LyricDocument {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some((header, body)) = rest.split_once(']') else {
            continue;
        };
        let Some((s_str, d_str)) = header.split_once(',') else {
            continue;
        };
        let (Ok(start_ms), Ok(duration_ms)) = (s_str.parse::<u64>(), d_str.parse::<u64>()) else {
            continue;
        };

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut cursor = body;
        while let Some(open) = cursor.find('(') {
            let word_text = &cursor[..open];
            let Some(close) = cursor[open..].find(')') else {
                break;
            };
            let meta = &cursor[open + 1..open + close];
            if let Some((ws, wd)) = meta.split_once(',') {
                if let (Ok(w_start), Ok(w_dur)) = (ws.parse::<u64>(), wd.parse::<u64>()) {
                    words.push(LyricWord {
                        text: word_text.to_owned(),
                        start_ms: w_start,
                        duration_ms: w_dur,
                    });
                    full_text.push_str(word_text);
                }
            }
            cursor = &cursor[open + close + 1..];
        }
        if !full_text.trim().is_empty() {
            lines.push(LyricLine {
                start_ms,
                duration_ms,
                text: full_text,
                translation: None,
                words,
            });
        }
    }
    lines.sort_by_key(|l| l.start_ms);
    LyricDocument {
        is_karaoke: !lines.is_empty(),
        lines,
    }
}

pub fn parse_krc_text(raw: &str) -> LyricDocument {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some((header, body)) = rest.split_once(']') else {
            continue;
        };
        let Some((s_str, d_str)) = header.split_once(',') else {
            continue;
        };
        let (Ok(start_ms), Ok(duration_ms)) = (s_str.parse::<u64>(), d_str.parse::<u64>()) else {
            continue;
        };

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut cursor = body;
        while let Some(open) = cursor.find('<') {
            let Some(close) = cursor[open..].find('>') else {
                break;
            };
            let meta = &cursor[open + 1..open + close];
            let after = &cursor[open + close + 1..];
            let next_open = after.find('<').unwrap_or(after.len());
            let word_text = &after[..next_open];
            let mut parts = meta.split(',');
            if let (Some(off), Some(wd)) = (parts.next(), parts.next()) {
                if let (Ok(w_off), Ok(w_dur)) = (off.parse::<u64>(), wd.parse::<u64>()) {
                    words.push(LyricWord {
                        text: word_text.to_owned(),
                        start_ms: start_ms + w_off,
                        duration_ms: w_dur,
                    });
                    full_text.push_str(word_text);
                }
            }
            cursor = &after[next_open..];
        }
        if !full_text.trim().is_empty() {
            lines.push(LyricLine {
                start_ms,
                duration_ms,
                text: full_text,
                translation: None,
                words,
            });
        }
    }
    lines.sort_by_key(|l| l.start_ms);
    LyricDocument {
        is_karaoke: !lines.is_empty(),
        lines,
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_s) = tag.split_once(':')?;
    let mins: u64 = min_s.trim().parse().ok()?;
    let (secs, frac_ms) = if let Some((s, f)) = sec_s.split_once('.') {
        let secs: u64 = s.parse().ok()?;
        let frac = match f.len() {
            0 => 0,
            1 => f.parse::<u64>().ok()? * 100,
            2 => f.parse::<u64>().ok()? * 10,
            _ => f[..3].parse::<u64>().ok()?,
        };
        (secs, frac)
    } else {
        (sec_s.parse().ok()?, 0)
    };
    Some(mins * 60_000 + secs * 1_000 + frac_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yrc_with_translation() {
        let yrc = "[12000,3000](12000,500,0)你(12500,500,0)好";
        let tr = "[00:12.05]Hello";
        let doc = parse_lyrics(yrc, Some(tr));
        assert!(doc.is_karaoke);
        assert_eq!(doc.lines.len(), 1);
        assert_eq!(doc.lines[0].text, "你好");
        assert_eq!(doc.lines[0].translation.as_deref(), Some("Hello"));
        assert_eq!(doc.lines[0].words.len(), 2);
    }

    #[test]
    fn parses_lrc_and_tracks_active_line() {
        let lrc = "[00:05.00]Line 1\n[00:10.50]Line 2\n";
        let doc = parse_lyrics(lrc, None);
        assert_eq!(doc.active_line_index(4_000), None);
        assert_eq!(doc.active_line_index(5_500), Some(0));
        assert_eq!(doc.active_line_index(12_000), Some(1));
    }
}
