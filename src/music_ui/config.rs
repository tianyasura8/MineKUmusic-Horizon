//! Categorized client settings persisted to `config/minekumusic/config.json`.

use crate::music_audio::{AcousticsPreset, EqPreset};
use crate::music_protocol::MusicSourceKind;
use crate::music_sources::AudioQuality;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    General,
    Audio,
    Hud,
    Lyrics,
    Mobile,
    Server,
}

impl SettingsCategory {
    pub fn all() -> &'static [Self] {
        &[
            Self::General,
            Self::Audio,
            Self::Hud,
            Self::Lyrics,
            Self::Mobile,
            Self::Server,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Audio => "音频与音效",
            Self::Hud => "HUD 挂件",
            Self::Lyrics => "歌词与动画",
            Self::Mobile => "移动端触控",
            Self::Server => "全服点歌",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CockpitColorMode {
    CoverAccent,
    Custom,
    CoverGradient,
    Rainbow,
    Aurora,
}

impl Default for CockpitColorMode {
    fn default() -> Self {
        Self::CoverAccent
    }
}

impl CockpitColorMode {
    pub fn next(self) -> Self {
        match self {
            Self::CoverAccent => Self::CoverGradient,
            Self::CoverGradient => Self::Rainbow,
            Self::Rainbow => Self::Aurora,
            Self::Aurora => Self::Custom,
            Self::Custom => Self::CoverAccent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CoverAccent => "封面主色",
            Self::Custom => "自定义色",
            Self::CoverGradient => "封面渐变",
            Self::Rainbow => "彩虹流动",
            Self::Aurora => "极光流动",
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_flash_scale() -> f32 {
    1.0
}
fn default_wiggle_fps() -> u32 {
    8
}
fn default_wiggle_amount() -> f32 {
    0.8
}
fn default_custom_color() -> u32 {
    0xFF8E_C5FF
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HudConfig {
    pub song_card_enabled: bool,
    pub dynamic_island_enabled: bool,
    pub cockpit_lyrics_enabled: bool,
    #[serde(default = "default_true")]
    pub side_cockpit_enabled: bool,
    #[serde(default = "default_true")]
    pub side_cockpit_right: bool,
    #[serde(default)]
    pub cockpit_color_mode: CockpitColorMode,
    #[serde(default = "default_custom_color")]
    pub cockpit_custom_color: u32,
    #[serde(default)]
    pub text_flash_enabled: bool,
    #[serde(default = "default_flash_scale")]
    pub text_flash_scale: f32,
    #[serde(default = "default_true")]
    pub word_pop_enabled: bool,
    #[serde(default = "default_true")]
    pub lyric_glow_enabled: bool,
    #[serde(default = "default_true")]
    pub lyric_wiggle_enabled: bool,
    #[serde(default = "default_wiggle_fps")]
    pub lyric_wiggle_fps: u32,
    #[serde(default = "default_wiggle_amount")]
    pub lyric_wiggle_amount: f32,
    pub world_3d_lyrics_enabled: bool,
    pub main_menu_widget_enabled: bool,
    pub show_lyric_translation: bool,
    pub world_lyrics_distance: f64,
    pub world_lyrics_height_offset: f64,
}

impl Default for HudConfig {
    fn default() -> Self {
        Self {
            song_card_enabled: true,
            dynamic_island_enabled: true,
            cockpit_lyrics_enabled: true,
            side_cockpit_enabled: true,
            side_cockpit_right: true,
            cockpit_color_mode: CockpitColorMode::CoverAccent,
            cockpit_custom_color: 0xFF8E_C5FF,
            text_flash_enabled: false,
            text_flash_scale: 1.0,
            word_pop_enabled: true,
            lyric_glow_enabled: true,
            lyric_wiggle_enabled: true,
            lyric_wiggle_fps: 8,
            lyric_wiggle_amount: 0.8,
            world_3d_lyrics_enabled: false,
            main_menu_widget_enabled: true,
            show_lyric_translation: true,
            world_lyrics_distance: 4.5,
            world_lyrics_height_offset: 1.6,
        }
    }
}

fn default_eq_gains() -> [f32; 10] {
    [0.0; 10]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    pub preferred_source: MusicSourceKind,
    pub preferred_quality: AudioQuality,
    pub master_volume: f32,
    pub suppress_vanilla_bgm: bool,
    pub loudness_normalization: bool,
    pub eq_preset: EqPreset,
    #[serde(default = "default_eq_gains")]
    pub eq_custom_gains_db: [f32; 10],
    pub acoustics: AcousticsPreset,
    /// Font scaling percentage (0.80 ..= 1.20).
    pub font_scale: f32,
    pub dynamic_cover_accent: bool,
    pub auto_join_server_channel: bool,
    pub mobile_touch_mode: bool,
    pub min_touch_target_dp: f32,
    pub hud: HudConfig,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            preferred_source: MusicSourceKind::Netease,
            preferred_quality: AudioQuality::ExHigh,
            master_volume: 0.85,
            suppress_vanilla_bgm: true,
            loudness_normalization: true,
            eq_preset: EqPreset::Flat,
            eq_custom_gains_db: [0.0; 10],
            acoustics: AcousticsPreset::Off,
            font_scale: 1.0,
            dynamic_cover_accent: true,
            auto_join_server_channel: false,
            mobile_touch_mode: cfg!(target_os = "android"),
            min_touch_target_dp: 40.0,
            hud: HudConfig::default(),
        }
    }
}

impl UiConfig {
    pub fn clamp_invariants(&mut self) {
        self.font_scale = self.font_scale.clamp(0.80, 1.20);
        self.master_volume = self.master_volume.clamp(0.0, 2.0);
        self.min_touch_target_dp = self.min_touch_target_dp.clamp(32.0, 56.0);
        self.hud.world_lyrics_distance = self.hud.world_lyrics_distance.clamp(2.0, 12.0);
        self.hud.text_flash_scale = self.hud.text_flash_scale.clamp(0.5, 2.0);
        self.hud.lyric_wiggle_fps = self.hud.lyric_wiggle_fps.clamp(4, 24);
        self.hud.lyric_wiggle_amount = self.hud.lyric_wiggle_amount.clamp(0.0, 2.0);
        for g in &mut self.eq_custom_gains_db {
            *g = g.clamp(-12.0, 12.0);
        }
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.clamp_invariants();
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, json)
    }
}
