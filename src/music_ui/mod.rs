//! Liquid-glass responsive music player UI, built-in lyric animation engine,
//! HUD widgets, QR matrix renderer, and mobile touch layout.

pub mod config;
pub mod lyric_anim;
pub mod qr;
pub mod renderer;
pub mod state;
pub mod theme;

pub use config::{CockpitColorMode, HudConfig, SettingsCategory, UiConfig};
pub use lyric_anim::{
    LyricAnimState, Spring, compute_animated_world_lyrics, render_bottom_karaoke_lyrics,
    render_now_playing_animated_lyrics, render_side_cockpit_lyrics, render_text_flash,
};
pub use qr::{QrMatrix, encode_qr};
pub use renderer::{
    HitAction, HitZone, UiCanvas, render_hud, render_main_menu_widget, render_screen,
};
pub use state::{
    DragTarget, MainTab, ModalState, PersonalView, PlayMode, PlayerPopup, ServerTab, ToastMessage,
    UiAction, UiState,
};
pub use theme::{ThemePalette, extract_accent_from_rgba};
