//! Complete UI navigation state, kinetic scroll & touch-drag tracking, modals, popups, and action dispatch.

use crate::music_audio::{AcousticsPreset, EqPreset, PerSongTuning};
use crate::music_protocol::{MusicSourceKind, SongRef};
use crate::music_sources::{AudioQuality, LyricDocument, PersonalPlaylist, QrLoginSession, TrackItem};

use super::config::{SettingsCategory, UiConfig};
use super::lyric_anim::LyricAnimState;
use super::theme::ThemePalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Personal,
    Server,
    NowPlaying,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalView {
    Home,
    Playlists,
    PlaylistTracks,
    DailyRecommend,
    PersonalFm,
    CloudDisk,
    ArtistDetail,
    AlbumDetail,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerTab {
    Queue,
    Search,
    History,
    Accounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    Sequence,
    RepeatOne,
    Shuffle,
}

impl PlayMode {
    pub fn next(self) -> Self {
        match self {
            Self::Sequence => Self::RepeatOne,
            Self::RepeatOne => Self::Shuffle,
            Self::Shuffle => Self::Sequence,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sequence => "顺序",
            Self::RepeatOne => "单曲",
            Self::Shuffle => "随机",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerPopup {
    None,
    Quality,
    Eq,
    Tune,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragTarget {
    None,
    SeekBar { rect: [f32; 4] },
    VolumeBar { rect: [f32; 4] },
    EqBand { band: usize, rect: [f32; 4] },
    ScrollList,
}

#[derive(Debug, Clone)]
pub enum ModalState {
    None,
    /// Server point-song fee confirmation (60s countdown).
    RequestConfirmation,
    /// Confirm leaving server channel to play personal song.
    PersonalPlayConfirm { pending_track: TrackItem },
    /// QR code login for personal source or server shared VIP account.
    QrLogin { session: QrLoginSession, for_server: bool },
    /// Android/mobile-friendly track action sheet (replaces right-click menu).
    TrackContextMenu { track: TrackItem },
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub text: String,
    pub is_error: bool,
    pub expires_at_ms: u64,
}

/// High-level user intent emitted by UI clicks/taps/drags/keys for the host crate to execute.
#[derive(Debug, Clone)]
pub enum UiAction {
    CloseScreen,
    TogglePlayPause,
    TogglePlayMode,
    NextTrack,
    PrevTrack,
    SeekRatio(f32),
    SetVolume(f32),
    SetQuality(AudioQuality),
    SetEqPreset(EqPreset),
    SetEqBand { band: usize, gain_db: f32 },
    ResetEq,
    SetTuning(PerSongTuning),
    SetAcoustics(AcousticsPreset),
    PlayPersonalTrack(TrackItem),
    ConfirmPersonalPlay(TrackItem),
    EnqueuePersonalTrack(TrackItem),
    PlayQueueIndex(usize),
    RemoveQueueIndex(usize),
    ClearQueue,
    SearchPersonal { source: MusicSourceKind, query: String },
    LoadPersonalPlaylists,
    OpenPersonalPlaylist { id: String, name: String },
    LoadDailyRecommend,
    LoadPersonalFm,
    LoadCloudDisk,
    StartPersonalQrLogin(MusicSourceKind),
    // Server channel actions
    JoinServerChannel,
    LeaveServerChannel,
    SearchServer { source: String, query: String },
    RequestServerSong(SongRef),
    ConfirmServerFee,
    CancelServerFee,
    WithdrawServerEntry(String),
    VoteSkipServer,
    RefreshServerAudio,
    StartServerQrLogin(MusicSourceKind),
    ContributeServerAccount(MusicSourceKind),
    WithdrawServerAccount(MusicSourceKind),
    SaveConfig,
}

/// Complete client UI state (shared by screen, HUD, and touch/pointer input handlers).
pub struct UiState {
    pub config: UiConfig,
    pub palette: ThemePalette,
    pub main_tab: MainTab,
    pub personal_view: PersonalView,
    pub server_tab: ServerTab,
    pub settings_category: SettingsCategory,
    pub play_mode: PlayMode,
    pub popup: PlayerPopup,
    pub modal: ModalState,

    pub active_source: MusicSourceKind,
    pub search_input: String,
    pub search_focused: bool,
    pub scroll_offset: f32,
    pub scroll_velocity: f32,
    pub scroll_max: f32,

    pub personal_playlists: Vec<PersonalPlaylist>,
    pub active_playlist_name: String,
    pub personal_tracks: Vec<TrackItem>,
    pub personal_queue: Vec<TrackItem>,
    pub personal_queue_index: usize,
    pub current_track_title: String,
    pub current_track_artist: String,
    pub current_track_album: String,
    pub current_track_cover_sprite: Option<String>,
    pub current_lyrics: LyricDocument,
    pub current_tuning: PerSongTuning,
    pub is_playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub spectrum_bars: [f32; 16],
    pub lyric_anim: LyricAnimState,

    pub qr_last_poll_ms: u64,
    pub qr_status_text: String,
    pub toast: Option<ToastMessage>,

    // Touch / pointer gesture & slider drag state
    pub active_drag: DragTarget,
    pub pointer_down_at_ms: Option<u64>,
    pub pointer_down_pos: [f32; 2],
    pub last_pointer_pos: [f32; 2],
    pub pointer_dragging: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new(UiConfig::default())
    }
}

impl UiState {
    pub fn new(config: UiConfig) -> Self {
        let active_source = config.preferred_source;
        Self {
            config,
            palette: ThemePalette::default(),
            main_tab: MainTab::Personal,
            personal_view: PersonalView::Home,
            server_tab: ServerTab::Queue,
            settings_category: SettingsCategory::General,
            play_mode: PlayMode::Sequence,
            popup: PlayerPopup::None,
            modal: ModalState::None,
            active_source,
            search_input: String::new(),
            search_focused: false,
            scroll_offset: 0.0,
            scroll_velocity: 0.0,
            scroll_max: 0.0,
            personal_playlists: Vec::new(),
            active_playlist_name: String::new(),
            personal_tracks: Vec::new(),
            personal_queue: Vec::new(),
            personal_queue_index: 0,
            current_track_title: String::new(),
            current_track_artist: String::new(),
            current_track_album: String::new(),
            current_track_cover_sprite: None,
            current_lyrics: LyricDocument::default(),
            current_tuning: PerSongTuning::default(),
            is_playing: false,
            position_ms: 0,
            duration_ms: 0,
            spectrum_bars: [0.0; 16],
            lyric_anim: LyricAnimState::default(),
            qr_last_poll_ms: 0,
            qr_status_text: "请使用对应音乐 App 扫码登录".to_owned(),
            toast: None,
            active_drag: DragTarget::None,
            pointer_down_at_ms: None,
            pointer_down_pos: [0.0, 0.0],
            last_pointer_pos: [0.0, 0.0],
            pointer_dragging: false,
        }
    }

    pub fn reset_scroll(&mut self) {
        self.scroll_offset = 0.0;
        self.scroll_velocity = 0.0;
    }

    /// Apply smooth kinetic inertia decay (called once per client tick at 20 Hz).
    pub fn tick_scroll(&mut self) {
        if !matches!(self.active_drag, DragTarget::ScrollList) && self.scroll_velocity.abs() > 0.25 {
            self.scroll_offset += self.scroll_velocity;
            self.scroll_velocity *= 0.84;
        } else if !matches!(self.active_drag, DragTarget::ScrollList) {
            self.scroll_velocity = 0.0;
        }
        if self.scroll_offset < 0.0 {
            self.scroll_offset = 0.0;
            self.scroll_velocity = 0.0;
        } else if self.scroll_offset > self.scroll_max {
            self.scroll_offset = self.scroll_max;
            self.scroll_velocity = 0.0;
        }
    }

    pub fn push_toast(&mut self, text: impl Into<String>, is_error: bool, now_ms: u64) {
        self.toast = Some(ToastMessage {
            text: text.into(),
            is_error,
            expires_at_ms: now_ms + 3_500,
        });
    }

    pub fn tick_toast(&mut self, now_ms: u64) {
        if let Some(t) = &self.toast {
            if now_ms >= t.expires_at_ms {
                self.toast = None;
            }
        }
    }

    pub fn active_lyric_lines(&self) -> (Option<&str>, Option<&str>) {
        let Some(idx) = self.current_lyrics.active_line_index(self.position_ms) else {
            return (None, None);
        };
        let line = &self.current_lyrics.lines[idx];
        let trans = if self.config.hud.show_lyric_translation {
            line.translation.as_deref()
        } else {
            None
        };
        (Some(line.text.as_str()), trans)
    }

    pub fn handle_char_input(&mut self, c: char) {
        if !self.search_focused || c.is_control() {
            return;
        }
        if self.search_input.chars().count() < 64 {
            self.search_input.push(c);
        }
    }

    pub fn handle_key_input(&mut self, key: &str) -> Option<UiAction> {
        if key == "key.keyboard.escape" {
            if !matches!(self.modal, ModalState::None) {
                self.modal = ModalState::None;
                return None;
            }
            if self.popup != PlayerPopup::None {
                self.popup = PlayerPopup::None;
                return None;
            }
            return Some(UiAction::CloseScreen);
        }
        if self.search_focused {
            if key == "key.keyboard.backspace" {
                self.search_input.pop();
                return None;
            }
            if key == "key.keyboard.enter" || key == "key.keyboard.keypad.enter" {
                let q = self.search_input.trim().to_owned();
                if !q.is_empty() {
                    return match self.main_tab {
                        MainTab::Server => Some(UiAction::SearchServer {
                            source: self.active_source.as_str().to_owned(),
                            query: q,
                        }),
                        _ => {
                            self.personal_view = PersonalView::Search;
                            self.reset_scroll();
                            Some(UiAction::SearchPersonal {
                                source: self.active_source,
                                query: q,
                            })
                        }
                    };
                }
            }
            return None;
        }
        if key == "key.keyboard.space" {
            return Some(UiAction::TogglePlayPause);
        }
        None
    }
}
