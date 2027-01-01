//! Complete built-in lyric & subtitle animation engine ported from upstream MineKUmusic:
//! - `Spring`: 1/240s substep spring-damper physics (`Spring.kt`)
//! - `SideLyrics`: spring-scrolled side cockpit display with 5 color modes, word-by-word karaoke sweep,
//!   glow halo, beat pulse, and hand-drawn wiggle (`SideLyrics.kt`)
//! - `TextFlash`: equal-width typographic word-slam blocks synced to YRC/QRC/KRC timestamps & beat kick (`TextFlash.kt`)
//! - `WordPop` + `Glow` + `Wiggle` for Bottom Karaoke Lyrics, Now Playing screen, and 3D WorldText lyrics.

use crate::music_sources::{LyricDocument, LyricLine};

use super::config::{CockpitColorMode, HudConfig};
use super::renderer::{UiCanvas, WorldLyricLayout};
use super::state::UiState;

/// Substepped spring-damper solver matching upstream `Spring.kt` (1/240s step).
#[derive(Debug, Clone)]
pub struct Spring {
    pub k: f32,
    pub d: f32,
    pub x: f32,
    pub v: f32,
}

impl Spring {
    pub fn new(k: f32, d: f32, initial: f32) -> Self {
        Self {
            k,
            d,
            x: initial,
            v: 0.0,
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.x = value;
        self.v = 0.0;
    }

    pub fn step(&mut self, target: f32, frame_dt: f32) {
        let mut dt = frame_dt.clamp(0.0, 0.08);
        while dt > 0.0 {
            let h = dt.min(1.0 / 240.0);
            self.v += ((target - self.x) * self.k - self.v * self.d) * h;
            self.x += self.v * h;
            dt -= h;
        }
        if (target - self.x).abs() < 0.0005 && self.v.abs() < 0.001 {
            self.x = target;
            self.v = 0.0;
        }
    }
}

#[derive(Debug, Clone)]
struct FlashPiece {
    text: String,
    start_ms: u64,
    slam: bool,
}

#[derive(Debug, Clone)]
struct FlashRow {
    units: Vec<FlashPiece>,
    current_scale: f32,
}

impl FlashRow {
    fn visible_text(&self, pos_ms: u64) -> String {
        let mut out = String::new();
        for u in &self.units {
            if u.start_ms <= pos_ms {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&u.text);
            }
        }
        out
    }

    fn newest_piece(&self, pos_ms: u64) -> Option<&FlashPiece> {
        self.units
            .iter()
            .filter(|u| u.start_ms <= pos_ms)
            .max_by_key(|u| u.start_ms)
    }
}

#[derive(Debug, Clone)]
struct FlashBlock {
    line_start_ms: u64,
    rows: Vec<FlashRow>,
    crimson: bool,
    glow: bool,
    fade_alpha: f32,
}

/// Persistent per-frame subtitle animation state stored inside `UiState`.
#[derive(Debug, Clone)]
pub struct LyricAnimState {
    pub side_scroll: Spring,
    pub now_playing_scroll: Spring,
    pub appear: f32,
    pub beat_energy: f32,
    pub time_sec: f32,
    pub last_tick_ms: u64,
    last_track_title: String,
    current_flash: Option<FlashBlock>,
    fading_flash: Option<FlashBlock>,
}

impl Default for LyricAnimState {
    fn default() -> Self {
        Self {
            side_scroll: Spring::new(150.0, 22.0, 0.0),
            now_playing_scroll: Spring::new(140.0, 21.0, 0.0),
            appear: 0.0,
            beat_energy: 0.0,
            time_sec: 0.0,
            last_tick_ms: 0,
            last_track_title: String::new(),
            current_flash: None,
            fading_flash: None,
        }
    }
}

impl LyricAnimState {
    /// Advance all lyric springs, fade envelopes, beat-pulse follower, and TextFlash blocks.
    pub fn tick(
        &mut self,
        now_ms: u64,
        track_title: &str,
        lyrics: &LyricDocument,
        position_ms: u64,
        is_playing: bool,
        spectrum_bars: &[f32; 16],
    ) {
        let dt = if self.last_tick_ms == 0 {
            0.05
        } else {
            ((now_ms.saturating_sub(self.last_tick_ms)) as f32 / 1000.0).clamp(0.005, 0.08)
        };
        self.last_tick_ms = now_ms;
        self.time_sec = (self.time_sec + dt) % 3600.0;

        // Beat kick energy from lowest 4 spectrum bands
        let bass = (spectrum_bars[0] * 0.40
            + spectrum_bars[1] * 0.30
            + spectrum_bars[2] * 0.20
            + spectrum_bars[3] * 0.10)
            .clamp(0.0, 1.0);
        if bass > self.beat_energy {
            self.beat_energy = self.beat_energy * 0.35 + bass * 0.65;
        } else {
            self.beat_energy = (self.beat_energy * (-dt * 7.5).exp()).max(0.0);
        }

        let want = if is_playing && !lyrics.lines.is_empty() {
            1.0
        } else {
            0.0
        };
        self.appear += (want - self.appear) * (1.0 - (-dt / 0.18).exp());

        let active_idx = lyrics.active_line_index(position_ms).unwrap_or(0) as f32;
        let track_changed = self.last_track_title != track_title;
        if track_changed {
            self.last_track_title = track_title.to_owned();
            self.side_scroll.snap(active_idx);
            self.now_playing_scroll.snap(active_idx);
            self.current_flash = None;
            self.fading_flash = None;
        } else {
            if (active_idx - self.side_scroll.x).abs() > 4.0 {
                self.side_scroll.snap(active_idx);
                self.now_playing_scroll.snap(active_idx);
            } else {
                self.side_scroll.step(active_idx, dt);
                self.now_playing_scroll.step(active_idx, dt);
            }
        }

        // Update TextFlash active & fading blocks
        if let Some(idx) = lyrics.active_line_index(position_ms) {
            let line = &lyrics.lines[idx];
            let need_new = self
                .current_flash
                .as_ref()
                .is_none_or(|b| b.line_start_ms != line.start_ms);
            if need_new {
                if let Some(prev) = self.current_flash.take() {
                    self.fading_flash = Some(prev);
                }
                let end_ms = if line.duration_ms > 0 {
                    line.start_ms + line.duration_ms
                } else if let Some(next) = lyrics.lines.get(idx + 1) {
                    next.start_ms.max(line.start_ms + 300)
                } else {
                    line.start_ms + 3500
                };
                self.current_flash = Some(build_flash_block(line, end_ms));
            }
        }
        if let Some(fading) = &mut self.fading_flash {
            fading.fade_alpha -= dt * 3.4;
            if fading.fade_alpha <= 0.01 {
                self.fading_flash = None;
            }
        }
    }
}

fn is_cjk(c: char) -> bool {
    let cp = c as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
}

fn display_len(s: &str) -> usize {
    s.chars().map(|c| if is_cjk(c) { 2 } else { 1 }).sum()
}

fn split_flash_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut latin = String::new();
    let mut cjk: Vec<char> = Vec::new();

    let flush_latin = |latin: &mut String, out: &mut Vec<String>| {
        let trimmed = latin.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_uppercase());
        }
        latin.clear();
    };
    let flush_cjk = |cjk: &mut Vec<char>, out: &mut Vec<String>| {
        let mut i = 0;
        while i < cjk.len() {
            let end = (i + 2).min(cjk.len());
            out.push(cjk[i..end].iter().collect());
            i = end;
        }
        cjk.clear();
    };

    for c in text.chars() {
        if is_cjk(c) {
            flush_latin(&mut latin, &mut out);
            cjk.push(c);
        } else if c.is_whitespace() || "，。！？、,.!?;；:：\"“”".contains(c) {
            flush_latin(&mut latin, &mut out);
            flush_cjk(&mut cjk, &mut out);
        } else {
            flush_cjk(&mut cjk, &mut out);
            latin.push(c);
        }
    }
    flush_latin(&mut latin, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

fn build_flash_block(line: &LyricLine, end_ms: u64) -> FlashBlock {
    let mut units = Vec::new();
    if !line.words.is_empty() {
        let mut pending = String::new();
        let mut pending_start = line.start_ms;
        for w in &line.words {
            let t = w.text.trim().to_uppercase();
            if t.is_empty() {
                continue;
            }
            if t.chars().count() == 1 && t.chars().next().is_some_and(is_cjk) {
                if pending.is_empty() {
                    pending_start = w.start_ms;
                }
                pending.push_str(&t);
                if pending.chars().count() >= 2 {
                    units.push(FlashPiece {
                        text: std::mem::take(&mut pending),
                        start_ms: pending_start,
                        slam: false,
                    });
                }
            } else {
                if !pending.is_empty() {
                    units.push(FlashPiece {
                        text: std::mem::take(&mut pending),
                        start_ms: pending_start,
                        slam: false,
                    });
                }
                units.push(FlashPiece {
                    text: t,
                    start_ms: w.start_ms,
                    slam: false,
                });
            }
        }
        if !pending.is_empty() {
            units.push(FlashPiece {
                text: pending,
                start_ms: pending_start,
                slam: false,
            });
        }
    } else {
        let toks = split_flash_tokens(&line.text);
        let dur = end_ms.saturating_sub(line.start_ms).max(300) as f64;
        let span = (dur * 0.8).min((toks.len() as f64) * 380.0);
        let denom = toks.len().max(1) as f64;
        for (i, tok) in toks.into_iter().enumerate() {
            let start_ms = line.start_ms + ((span * (i as f64)) / denom) as u64;
            units.push(FlashPiece {
                text: tok,
                start_ms,
                slam: false,
            });
        }
    }

    // Deterministic ~22% slam selection for longer tokens
    for (idx, u) in units.iter_mut().enumerate() {
        let h = line.start_ms.wrapping_mul(31).wrapping_add((idx as u64) * 17);
        if display_len(&u.text) >= 3 && (h % 9) < 2 {
            u.slam = true;
        }
    }

    // Group into equal-width rows (short tokens pair up, long tokens take own row)
    let mut rows: Vec<FlashRow> = Vec::new();
    let mut cur_units: Vec<FlashPiece> = Vec::new();
    let mut row_len = 0usize;
    for u in units {
        let l = display_len(&u.text);
        let fits = cur_units.is_empty()
            || (l <= 3 && row_len + 1 + l <= 8)
            || (row_len <= 3 && row_len + 1 + l <= 9);
        if !fits {
            rows.push(FlashRow {
                units: std::mem::take(&mut cur_units),
                current_scale: 1.0,
            });
            row_len = 0;
        }
        if !cur_units.is_empty() {
            row_len += 1;
        }
        row_len += l;
        cur_units.push(u);
    }
    if !cur_units.is_empty() {
        rows.push(FlashRow {
            units: cur_units,
            current_scale: 1.0,
        });
    }

    let hash = line.start_ms.wrapping_mul(2654435761) >> 24;
    FlashBlock {
        line_start_ms: line.start_ms,
        rows,
        crimson: (hash % 5) == 0,
        glow: (hash % 2) == 0,
        fade_alpha: 1.0,
    }
}

fn with_alpha(argb: u32, alpha: f32) -> u32 {
    let a = ((alpha.clamp(0.0, 1.0)) * 255.0).round() as u32;
    (a << 24) | (argb & 0x00FF_FFFF)
}

fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let k = t.clamp(0.0, 1.0);
    let r1 = ((a >> 16) & 0xFF) as f32;
    let g1 = ((a >> 8) & 0xFF) as f32;
    let b1 = (a & 0xFF) as f32;
    let r2 = ((b >> 16) & 0xFF) as f32;
    let g2 = ((b >> 8) & 0xFF) as f32;
    let b2 = (b & 0xFF) as f32;
    let r = (r1 + (r2 - r1) * k).round().clamp(0.0, 255.0) as u32;
    let g = (g1 + (g2 - g1) * k).round().clamp(0.0, 255.0) as u32;
    let bl = (b1 + (b2 - b1) * k).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | bl
}

fn hsv_to_argb(h_deg: f32, s: f32, v: f32) -> u32 {
    let h = ((h_deg % 360.0) + 360.0) % 360.0;
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let rb = ((r + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let gb = ((g + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let bb = ((b + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (rb << 16) | (gb << 8) | bb
}

fn resolve_cockpit_color(hud: &HudConfig, accent: u32, time_sec: f32, row_phase: f32, beat: f32) -> u32 {
    let base = match hud.cockpit_color_mode {
        CockpitColorMode::CoverAccent => accent,
        CockpitColorMode::Custom => hud.cockpit_custom_color,
        CockpitColorMode::CoverGradient => {
            let t = ((time_sec * 0.45 + row_phase * 0.25).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
            mix_rgb(accent, 0xFFFF_FFFF, t * 0.45)
        }
        CockpitColorMode::Rainbow => hsv_to_argb(time_sec * 42.0 + row_phase * 28.0, 0.72, 1.0),
        CockpitColorMode::Aurora => {
            let wave = (time_sec * 0.7 + row_phase * 0.6).sin() * 0.5 + 0.5;
            let aurora_b = hsv_to_argb(175.0 + wave * 115.0, 0.65, 0.98);
            mix_rgb(accent, aurora_b, 0.55)
        }
    };
    mix_rgb(base, 0xFFFF_FFFF, beat * 0.35)
}

/// Deterministic low-FPS hand-drawn wiggle jitter (default 8 fps).
fn wiggle_offset(hud: &HudConfig, seed: u64, time_sec: f32) -> [f32; 2] {
    if !hud.lyric_wiggle_enabled || hud.lyric_wiggle_amount <= 0.01 {
        return [0.0, 0.0];
    }
    let frame = (time_sec * hud.lyric_wiggle_fps.max(1) as f32).floor() as u64;
    let h1 = (frame.wrapping_mul(2654435761) ^ seed.wrapping_mul(2246822519)).wrapping_mul(3266489917);
    let h2 = (h1 ^ (h1 >> 15)).wrapping_mul(668265263);
    let rx = (((h1 & 0xFFFF) as f32) / 32768.0) - 1.0;
    let ry = (((h2 & 0xFFFF) as f32) / 32768.0) - 1.0;
    [rx * hud.lyric_wiggle_amount, ry * hud.lyric_wiggle_amount]
}

/// Draw glowing text with soft outer halo + crisp core (Deep Glow style).
fn draw_glow_text(
    canvas: &mut dyn UiCanvas,
    text: &str,
    pos: [f32; 2],
    core_argb: u32,
    halo_argb: u32,
    scale: f32,
    glow: bool,
) {
    if glow {
        let a = ((core_argb >> 24) & 0xFF) as f32 / 255.0;
        let halo = with_alpha(halo_argb, a * 0.32);
        for [dx, dy] in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
            canvas.text_scaled(text, [pos[0] + dx * scale, pos[1] + dy * scale], halo, false, scale);
        }
    }
    canvas.text_scaled(text, pos, core_argb, true, scale);
}

/// Draw a single lyric line with word-by-word karaoke sweep & Word Pop bounce.
fn draw_karaoke_line(
    canvas: &mut dyn UiCanvas,
    line: &LyricLine,
    line_progress: f32,
    position_ms: u64,
    origin_x: f32,
    origin_y: f32,
    base_scale: f32,
    lit_color: u32,
    dim_color: u32,
    alpha: f32,
    hud: &HudConfig,
    time_sec: f32,
) {
    if !line.words.is_empty() {
        let mut x = origin_x;
        for (wi, w) in line.words.iter().enumerate() {
            let [wx, wy] = wiggle_offset(hud, line.start_ms ^ (wi as u64), time_sec);
            let active = position_ms >= w.start_ms;
            let elapsed = position_ms.saturating_sub(w.start_ms) as f32;
            let pop = if active && hud.word_pop_enabled && elapsed < 260.0 {
                let t = elapsed / 260.0;
                1.0 + (1.0 - t) * (1.0 - t) * 0.24
            } else {
                1.0
            };
            let w_scale = base_scale * pop;
            let y_lift = if active && hud.word_pop_enabled && elapsed < 260.0 {
                -2.5 * (1.0 - elapsed / 260.0)
            } else {
                0.0
            };
            let color = with_alpha(if active { lit_color } else { dim_color }, alpha);
            draw_glow_text(
                canvas,
                &w.text,
                [x + wx, origin_y + wy + y_lift],
                color,
                lit_color,
                w_scale,
                active && hud.lyric_glow_enabled,
            );
            x += canvas.text_width(&w.text) * base_scale;
        }
        return;
    }

    // Fallback for plain LRC: split characters by linear line progress for smooth karaoke sweep
    let chars: Vec<char> = line.text.chars().collect();
    let lit_count = ((chars.len() as f32) * line_progress).ceil() as usize;
    let lit_str: String = chars.iter().take(lit_count).collect();
    let rest_str: String = chars.iter().skip(lit_count).collect();
    let [wx, wy] = wiggle_offset(hud, line.start_ms, time_sec);
    if !lit_str.is_empty() {
        draw_glow_text(
            canvas,
            &lit_str,
            [origin_x + wx, origin_y + wy],
            with_alpha(lit_color, alpha),
            lit_color,
            base_scale,
            hud.lyric_glow_enabled,
        );
    }
    if !rest_str.is_empty() {
        let offset = canvas.text_width(&lit_str) * base_scale;
        canvas.text_scaled(
            &rest_str,
            [origin_x + offset + wx, origin_y + wy],
            with_alpha(dim_color, alpha * 0.72),
            true,
            base_scale,
        );
    }
}

/// 1. Side Cockpit Lyrics (`SideLyrics.kt`): multi-line spring-scrolled side display with 5 color modes.
pub fn render_side_cockpit_lyrics(canvas: &mut dyn UiCanvas, ui: &UiState) {
    let hud = &ui.config.hud;
    if !hud.side_cockpit_enabled || ui.lyric_anim.appear < 0.02 || ui.current_lyrics.lines.is_empty() {
        return;
    }
    let [w, h] = canvas.size();
    let fs = ui.config.font_scale;
    let active_idx = ui.current_lyrics.active_line_index(ui.position_ms).unwrap_or(0);
    let scroll = ui.lyric_anim.side_scroll.x;
    let center_y = h * 0.48;
    let line_gap = 24.0 * fs;
    let margin = 16.0;
    let beat_boost = 1.0 + ui.lyric_anim.beat_energy * 0.06;

    let start = active_idx.saturating_sub(3);
    let end = (active_idx + 5).min(ui.current_lyrics.lines.len());
    for idx in start..end {
        let line = &ui.current_lyrics.lines[idx];
        let rel = (idx as f32) - scroll;
        let dist = rel.abs();
        let alpha = ((1.0 - dist * 0.28).clamp(0.0, 1.0)) * ui.lyric_anim.appear;
        if alpha < 0.04 {
            continue;
        }
        let is_cur = idx == active_idx;
        let scale = if is_cur { fs * 1.08 * beat_boost } else { fs * 0.86 };
        let y = center_y + rel * line_gap;
        let line_w = canvas.text_width(&line.text) * scale;
        let x = if hud.side_cockpit_right {
            (w - margin - line_w).max(w * 0.52)
        } else {
            margin
        };
        let accent = resolve_cockpit_color(
            hud,
            ui.palette.accent,
            ui.lyric_anim.time_sec,
            idx as f32,
            if is_cur { ui.lyric_anim.beat_energy } else { 0.0 },
        );
        if is_cur {
            let prog = ui.current_lyrics.line_progress(idx, ui.position_ms);
            draw_karaoke_line(
                canvas,
                line,
                prog,
                ui.position_ms,
                x,
                y,
                scale,
                accent,
                ui.palette.text_secondary,
                alpha,
                hud,
                ui.lyric_anim.time_sec,
            );
            if hud.show_lyric_translation {
                if let Some(tr) = &line.translation {
                    let tr_scale = fs * 0.78;
                    let tr_w = canvas.text_width(tr) * tr_scale;
                    let tx = if hud.side_cockpit_right {
                        (w - margin - tr_w).max(w * 0.52)
                    } else {
                        margin
                    };
                    canvas.text_scaled(
                        tr,
                        [tx, y + 12.5 * fs],
                        with_alpha(ui.palette.text_secondary, alpha * 0.85),
                        true,
                        tr_scale,
                    );
                }
            }
        } else {
            canvas.text_scaled(
                &line.text,
                [x, y],
                with_alpha(ui.palette.text_muted, alpha * 0.8),
                true,
                scale,
            );
        }
    }
}

/// 2. TextFlash (`TextFlash.kt`): kinetic word-slam equal-width blocks synced to beat energy.
pub fn render_text_flash(canvas: &mut dyn UiCanvas, ui: &UiState) {
    let hud = &ui.config.hud;
    if !hud.text_flash_enabled || !ui.is_playing {
        return;
    }
    let [w, h] = canvas.size();
    let target_w = (w * 0.42 * hud.text_flash_scale).clamp(160.0, w * 0.78);
    let beat_pulse = 1.0 + ui.lyric_anim.beat_energy * 0.14;

    let draw_block = |canvas: &mut dyn UiCanvas, block: &FlashBlock, alpha: f32| {
        let visible_rows: Vec<(String, f32)> = block
            .rows
            .iter()
            .filter_map(|row| {
                let txt = row.visible_text(ui.position_ms);
                if txt.is_empty() {
                    return None;
                }
                let raw_w = canvas.text_width(&txt).max(12.0);
                let mut row_scale = (target_w / raw_w).clamp(1.0, 3.2) * hud.text_flash_scale;
                if let Some(newest) = row.newest_piece(ui.position_ms) {
                    let age = ui.position_ms.saturating_sub(newest.start_ms) as f32;
                    if age < 220.0 {
                        let t = 1.0 - (age / 220.0);
                        row_scale *= if newest.slam { 1.0 + t * t * 0.75 } else { 1.0 + t * 0.18 };
                    }
                }
                Some((txt, row_scale * beat_pulse))
            })
            .collect();
        if visible_rows.is_empty() {
            return;
        }
        let total_h: f32 = visible_rows.iter().map(|(_, s)| 11.0 * s + 4.0).sum();
        let mut y = (h - total_h) * 0.46;
        let core = if block.crimson { 0xFFFF_4B5C } else { 0xFFFF_FFFF };
        let halo = if block.crimson { 0xFFFF_1744 } else { ui.palette.accent };
        for (ri, (txt, sc)) in visible_rows.into_iter().enumerate() {
            let tw = canvas.text_width(&txt) * sc;
            let [wx, wy] = wiggle_offset(hud, block.line_start_ms ^ (ri as u64), ui.lyric_anim.time_sec);
            draw_glow_text(
                canvas,
                &txt,
                [(w - tw) * 0.5 + wx, y + wy],
                with_alpha(core, alpha),
                halo,
                sc,
                block.glow && hud.lyric_glow_enabled,
            );
            y += 11.0 * sc + 4.0;
        }
    };

    if let Some(fading) = &ui.lyric_anim.fading_flash {
        draw_block(canvas, fading, fading.fade_alpha.clamp(0.0, 1.0));
    }
    if let Some(cur) = &ui.lyric_anim.current_flash {
        draw_block(canvas, cur, 1.0);
    }
}

/// 3. Animated Bottom-Center Cockpit Karaoke Lyrics (word-by-word highlight + pop + glow).
pub fn render_bottom_karaoke_lyrics(canvas: &mut dyn UiCanvas, ui: &UiState) {
    let hud = &ui.config.hud;
    if !hud.cockpit_lyrics_enabled {
        return;
    }
    let Some(idx) = ui.current_lyrics.active_line_index(ui.position_ms) else {
        return;
    };
    let line = &ui.current_lyrics.lines[idx];
    let [w, h] = canvas.size();
    let fs = ui.config.font_scale;
    let lw = canvas.text_width(&line.text) * fs;
    let lx = (w - lw) * 0.5;
    let ly = h - 74.0;
    let accent = resolve_cockpit_color(
        hud,
        ui.palette.accent,
        ui.lyric_anim.time_sec,
        idx as f32,
        ui.lyric_anim.beat_energy,
    );
    canvas.fill([lx - 10.0, ly - 4.0, lw + 20.0, 18.0 * fs], 0x7A00_0000);
    let prog = ui.current_lyrics.line_progress(idx, ui.position_ms);
    draw_karaoke_line(
        canvas,
        line,
        prog,
        ui.position_ms,
        lx,
        ly,
        fs,
        accent,
        ui.palette.text_primary,
        1.0,
        hud,
        ui.lyric_anim.time_sec,
    );
    if hud.show_lyric_translation {
        if let Some(tr) = &line.translation {
            let tw = canvas.text_width(tr) * fs * 0.85;
            canvas.text_scaled(
                tr,
                [(w - tw) * 0.5, ly + 16.0 * fs],
                ui.palette.text_secondary,
                true,
                fs * 0.85,
            );
        }
    }
}

/// 4. Spring-scrolled Word-by-Word Karaoke Lyrics for the Full-Screen `NowPlaying` Tab.
pub fn render_now_playing_animated_lyrics(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    rect: [f32; 4],
) {
    let [rx, ry, rw, rh] = rect;
    let hud = &ui.config.hud;
    let fs = ui.config.font_scale;
    if ui.current_lyrics.lines.is_empty() {
        let msg = "暂无歌词（支持 YRC / QRC / KRC 逐字动画与 LRC）";
        let mw = canvas.text_width(msg) * fs * 0.9;
        canvas.text_scaled(
            msg,
            [rx + (rw - mw) * 0.5, ry + rh * 0.42],
            ui.palette.text_muted,
            false,
            fs * 0.9,
        );
        return;
    }

    let active_idx = ui.current_lyrics.active_line_index(ui.position_ms).unwrap_or(0);
    let scroll = ui.lyric_anim.now_playing_scroll.x;
    let center_y = ry + rh * 0.46;
    let row_step = 28.0 * fs;

    let start = active_idx.saturating_sub(4);
    let end = (active_idx + 5).min(ui.current_lyrics.lines.len());
    for idx in start..end {
        let line = &ui.current_lyrics.lines[idx];
        let rel = (idx as f32) - scroll;
        let y = center_y + rel * row_step;
        if y < ry || y > ry + rh - 16.0 {
            continue;
        }
        let is_cur = idx == active_idx;
        let alpha = (1.0 - rel.abs() * 0.24).clamp(0.18, 1.0);
        let scale = if is_cur {
            fs * (1.16 + ui.lyric_anim.beat_energy * 0.05)
        } else {
            fs * 0.92
        };
        let lw = canvas.text_width(&line.text) * scale;
        let x = rx + (rw - lw) * 0.5;
        if is_cur {
            let prog = ui.current_lyrics.line_progress(idx, ui.position_ms);
            let accent = resolve_cockpit_color(
                hud,
                ui.palette.accent,
                ui.lyric_anim.time_sec,
                idx as f32,
                ui.lyric_anim.beat_energy,
            );
            draw_karaoke_line(
                canvas,
                line,
                prog,
                ui.position_ms,
                x,
                y,
                scale,
                accent,
                ui.palette.text_secondary,
                alpha,
                hud,
                ui.lyric_anim.time_sec,
            );
        } else {
            canvas.text_scaled(
                &line.text,
                [x, y],
                with_alpha(ui.palette.text_muted, alpha),
                false,
                scale,
            );
        }
        if hud.show_lyric_translation {
            if let Some(tr) = &line.translation {
                let tr_scale = fs * 0.82;
                let trw = canvas.text_width(tr) * tr_scale;
                let ty = y + 13.5 * fs;
                if ty <= ry + rh - 12.0 {
                    canvas.text_scaled(
                        tr,
                        [rx + (rw - trw) * 0.5, ty],
                        with_alpha(ui.palette.text_secondary, alpha * 0.85),
                        false,
                        tr_scale,
                    );
                }
            }
        }
    }
}

/// 5. Animated 3D WorldText lyrics with progressive Word-Pop reveal, beat scale & subtle wiggle.
pub fn compute_animated_world_lyrics(
    ui: &UiState,
    camera_pos: [f64; 3],
    yaw_rad: f64,
) -> Vec<WorldLyricLayout> {
    let hud = &ui.config.hud;
    if !hud.world_3d_lyrics_enabled || !ui.is_playing {
        return Vec::new();
    }
    let Some(idx) = ui.current_lyrics.active_line_index(ui.position_ms) else {
        return Vec::new();
    };
    let line = &ui.current_lyrics.lines[idx];

    // Progressive word-by-word reveal when WordPop is enabled
    let visible_text = if hud.word_pop_enabled && !line.words.is_empty() {
        let s: String = line
            .words
            .iter()
            .filter(|w| w.start_ms <= ui.position_ms)
            .map(|w| w.text.as_str())
            .collect();
        if s.is_empty() { line.text.clone() } else { s }
    } else {
        line.text.clone()
    };

    let [wx, wy] = wiggle_offset(hud, line.start_ms, ui.lyric_anim.time_sec);
    let dist = hud.world_lyrics_distance;
    let dx = -yaw_rad.sin() * dist + (wx as f64) * 0.03;
    let dz = yaw_rad.cos() * dist;
    let base_y = camera_pos[1] + hud.world_lyrics_height_offset + (wy as f64) * 0.03;
    let beat_scale = 1.0 + ui.lyric_anim.beat_energy * 0.08;
    let color = resolve_cockpit_color(
        hud,
        ui.palette.accent,
        ui.lyric_anim.time_sec,
        idx as f32,
        ui.lyric_anim.beat_energy,
    );

    let mut out = vec![WorldLyricLayout {
        position: [camera_pos[0] + dx, base_y, camera_pos[2] + dz],
        text: visible_text,
        color,
        scale: 1.35 * ui.config.font_scale * beat_scale,
    }];
    if hud.show_lyric_translation {
        if let Some(tr) = &line.translation {
            out.push(WorldLyricLayout {
                position: [camera_pos[0] + dx, base_y - 0.36, camera_pos[2] + dz],
                text: tr.clone(),
                color: ui.palette.text_secondary,
                scale: 1.0 * ui.config.font_scale,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_smoothly() {
        let mut s = Spring::new(150.0, 22.0, 0.0);
        for _ in 0..40 {
            s.step(5.0, 0.02);
        }
        assert!((s.x - 5.0).abs() < 0.05);
    }

    #[test]
    fn text_flash_splits_cjk_and_latin() {
        let toks = split_flash_tokens("Hello 世界和平!");
        assert_eq!(toks, vec!["HELLO", "世界", "和平"]);
    }
}
