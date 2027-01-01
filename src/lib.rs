//! Sunrise 26.3 native client mod entrypoint for **MineKUmusic-rs** (Full Edition).
//!
//! Bridges `music-protocol`, `music-sources`, `music-audio`, `music-channel`, and `music-ui`
//! to Sunrise 26.3 (`sunrise-mod-api` / `mod_api`) for both desktop and Android (`aarch64-linux-android`).
pub mod music_protocol;
pub mod music_sources;
pub mod music_audio;
pub mod music_channel;
pub mod music_ui;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mod_api::{
    AudioStreamRef, ClientHost, ClientPacketEvent, ClientPlayerLoggingInEvent,
    ClientPlayerLoggingOutEvent, ClientSetupEvent, ClientStoppingEvent, ClientTickPreEvent,
    DrawContext, Flow, GuiLayer, GuiLayerDrawEvent, GuiLayerPlacement, Hooks, Identifier,
    KeyMappingPreEvent, KeyRegistration, MusicEvent, PayloadBytes, PayloadId, RegisterGuiLayersEvent,
    Registrar, RegistrationContext, RenderLevelStage, RenderLevelStageEvent,
    ScreenCharTypedPreEvent, ScreenClosingEvent, ScreenKeyPressedPreEvent,
    ScreenMouseButtonPressedPreEvent, ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent,
    ScreenMouseScrolledPreEvent, ScreenRenderPostEvent, SoundSource, StreamPlacement, StreamSpec,
    WorldDepth, WorldText,
};
use crate::music_audio::{AudioEngine, EqPreset, PerSongTuning, TARGET_SAMPLE_RATE};
use crate::music_channel::{ChannelAction, SavedPersonalSession, ServerChannelState};
use crate::music_protocol::{Assembler, CHANNEL, decode_envelope};
use crate::music_sources::{AccountProfile, CredentialStore, QrPollStatus, TrackItem};
use crate::music_ui::renderer::compute_world_lyrics;
use crate::music_ui::{
    DragTarget, HitAction, HitZone, MainTab, ModalState, PersonalView, PlayMode, PlayerPopup,
    ThemePalette, UiAction, UiCanvas, UiConfig, UiState, extract_accent_from_rgba, render_hud,
    render_main_menu_widget, render_screen,
};

use crate::worker::{BackgroundWorker, WorkerEvent, WorkerTask};

pub const MOD_ID: &str = "minekumusic";
pub const HUD_LAYER_ID: &str = "minekumusic:hud";
pub const COVER_TEXTURE_ID: &str = "minekumusic:current_cover";
const KEY_OPEN_PLAYER: &str = "open_player";
const QR_POLL_INTERVAL_MS: u64 = 2_000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn now_nanos() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn config_dir() -> PathBuf {
    PathBuf::from("config").join("minekumusic")
}

/// Thin adapter wrapping Horizon 26.3's `DrawContext` as `crate::music_ui::UiCanvas`.
struct HorizonCanvas<'a> {
    draw: &'a mut dyn DrawContext,
}

impl UiCanvas for HorizonCanvas<'_> {
    fn size(&self) -> [f32; 2] {
        self.draw.size()
    }
    fn fill(&mut self, rect: [f32; 4], argb: u32) {
        self.draw.fill(rect, argb);
    }
    fn fill_gradient(&mut self, rect: [f32; 4], top: u32, bottom: u32) {
        self.draw.fill_gradient(rect, top, bottom);
    }
    fn text(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool) {
        self.draw.text(text, at, argb, shadow);
    }
    fn text_scaled(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool, scale: f32) {
        self.draw.text_scaled(text, at, argb, shadow, scale);
    }
    fn text_width(&self, text: &str) -> f32 {
        self.draw.text_width(text)
    }
    fn sprite(&mut self, name: &str, src: [f32; 4], dst: [f32; 4], tint: Option<u32>) -> bool {
        self.draw.sprite(name, src, dst, tint)
    }
    fn blur_behind(&mut self) {
        self.draw.blur_behind();
    }
}

struct ModRuntime {
    ui: UiState,
    server: ServerChannelState,
    assembler: Assembler,
    credentials: CredentialStore,
    audio: Arc<Mutex<AudioEngine>>,
    audio_stream: Option<AudioStreamRef>,
    audio_running: Arc<AtomicBool>,
    worker: BackgroundWorker,
    last_hits: Vec<HitZone>,
    pending_actions: Vec<UiAction>,
    pending_open_screen: bool,
    pending_close_screen: bool,
    cover_texture_ready: bool,
    shuffle_seed: u64,
}

impl ModRuntime {
    fn new() -> Self {
        let cfg_path = config_dir().join("config.json");
        let cred_path = config_dir().join("credentials.json");
        let config = UiConfig::load(&cfg_path);
        let credentials = CredentialStore::load(&cred_path);

        let mut audio_engine = AudioEngine::new();
        audio_engine.dsp.eq.apply_preset(config.eq_preset);
        for (band, &db) in config.eq_custom_gains_db.iter().enumerate() {
            if db.abs() > 0.01 {
                audio_engine.dsp.eq.set_band_db(band, db);
            }
        }
        audio_engine.dsp.normalizer.enabled = config.loudness_normalization;
        audio_engine.dsp.acoustics.preset = config.acoustics;
        audio_engine.dsp.master_gain = config.master_volume;

        Self {
            ui: UiState::new(config),
            server: ServerChannelState::new(env!("CARGO_PKG_VERSION")),
            assembler: Assembler::new(),
            credentials,
            audio: Arc::new(Mutex::new(audio_engine)),
            audio_stream: None,
            audio_running: Arc::new(AtomicBool::new(false)),
            worker: BackgroundWorker::spawn(),
            last_hits: Vec::new(),
            pending_actions: Vec::new(),
            pending_open_screen: false,
            pending_close_screen: false,
            cover_texture_ready: false,
            shuffle_seed: now_ms().wrapping_mul(6364136223846793005).wrapping_add(1),
        }
    }

    fn next_rand(&mut self) -> usize {
        self.shuffle_seed = self
            .shuffle_seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.shuffle_seed >> 33) as usize
    }

    fn start_audio_feeder(&mut self, host: &mut dyn ClientHost) {
        if self.audio_stream.is_some() {
            return;
        }
        let spec = StreamSpec::new(TARGET_SAMPLE_RATE, 2, SoundSource::Records)
            .with_placement(StreamPlacement::Flat)
            .with_volume(1.0)
            .with_prebuffer_ms(120);
        match host.open_audio_stream(&spec) {
            Ok(stream) => {
                self.audio_running.store(true, Ordering::SeqCst);
                let running = Arc::clone(&self.audio_running);
                let engine = Arc::clone(&self.audio);
                let feeder_stream = Arc::clone(&stream);
                let _ = thread::Builder::new()
                    .name("minekumusic-pcm-feeder".into())
                    .spawn(move || {
                        let mut pcm_buf = Vec::with_capacity(2048);
                        while running.load(Ordering::Relaxed) {
                            if feeder_stream.buffered_ms() < 180 {
                                let frames = {
                                    let mut guard = engine.lock().unwrap();
                                    guard.render_pcm_i16(960, &mut pcm_buf)
                                };
                                if frames > 0 {
                                    let _ = feeder_stream.push(&pcm_buf);
                                    continue;
                                }
                            }
                            thread::sleep(Duration::from_millis(12));
                        }
                    });
                self.audio_stream = Some(stream);
            }
            Err(err) => {
                log::warn!("MineKUmusic: failed to open Sunrise audio stream: {err:?}");
            }
        }
    }

    fn stop_audio_feeder(&mut self) {
        self.audio_running.store(false, Ordering::SeqCst);
        if let Some(stream) = self.audio_stream.take() {
            stream.stop();
        }
        if let Ok(mut eng) = self.audio.lock() {
            eng.stop();
        }
    }

    fn advance_personal_queue(&mut self) {
        if self.ui.personal_queue.is_empty() || self.server.joined {
            return;
        }
        let len = self.ui.personal_queue.len();
        self.ui.personal_queue_index = match self.ui.play_mode {
            PlayMode::RepeatOne => self.ui.personal_queue_index.min(len - 1),
            PlayMode::Sequence => (self.ui.personal_queue_index + 1) % len,
            PlayMode::Shuffle => {
                if len <= 1 {
                    0
                } else {
                    self.next_rand() % len
                }
            }
        };
        let next = self.ui.personal_queue[self.ui.personal_queue_index].clone();
        self.play_personal_track(next);
    }

    fn execute_channel_actions(&mut self, host: &mut dyn ClientHost, actions: Vec<ChannelAction>) {
        let payload_id = PayloadId(CHANNEL.to_owned());
        let now = now_ms();
        for action in actions {
            match action {
                ChannelAction::SendFrames(frames) => {
                    for frame in frames {
                        let _ = host.send_payload_to_server(&payload_id, PayloadBytes(frame));
                    }
                }
                ChannelAction::PlayServerAudio {
                    delivery,
                    start_pos_ms,
                } => {
                    let song_key = delivery
                        .song
                        .as_ref()
                        .map(|s| s.key())
                        .unwrap_or_else(|| delivery.entry_id.clone());
                    let cached = self
                        .audio
                        .lock()
                        .ok()
                        .and_then(|eng| eng.prefetch.get(&song_key));
                    if let Some(audio) = cached {
                        if let Ok(mut eng) = self.audio.lock() {
                            eng.load_track(song_key, audio, start_pos_ms, false);
                        }
                        if let Some(np) = &self.server.snapshot.now_playing {
                            self.ui.current_track_title = np.track.title.clone();
                            self.ui.current_track_artist = np.track.artist.clone();
                            self.ui.current_track_album = np.track.album.clone();
                            if let Some(url) = &np.track.cover_url {
                                self.worker.submit(WorkerTask::FetchCoverArt { url: url.clone() });
                            }
                        }
                    } else {
                        self.worker.submit(WorkerTask::DownloadServerAudio {
                            delivery,
                            start_pos_ms,
                            is_prefetch: false,
                        });
                    }
                }
                ChannelAction::PrefetchServerAudio(delivery) => {
                    self.worker.submit(WorkerTask::DownloadServerAudio {
                        delivery,
                        start_pos_ms: 0,
                        is_prefetch: true,
                    });
                }
                ChannelAction::ResyncAudio(target_pos_ms) => {
                    if let Ok(mut eng) = self.audio.lock() {
                        eng.seek_ms(target_pos_ms);
                    }
                }
                ChannelAction::StopServerAudio => {
                    if let Ok(mut eng) = self.audio.lock() {
                        eng.stop();
                    }
                }
                ChannelAction::SavePersonalSession => {
                    if let Some(track) = self.ui.personal_queue.get(self.ui.personal_queue_index).cloned() {
                        let (pos, playing) = self
                            .audio
                            .lock()
                            .map(|e| (e.position_ms(), e.is_actively_playing()))
                            .unwrap_or((0, false));
                        self.server.saved_personal = Some(SavedPersonalSession {
                            track,
                            position_ms: pos,
                            was_playing: playing,
                        });
                    }
                }
                ChannelAction::RestorePersonalSession(saved) => {
                    if saved.was_playing {
                        let cookie = self
                            .credentials
                            .cookie(saved.track.song.source)
                            .map(str::to_owned);
                        self.worker.submit(WorkerTask::ResolveAndDownloadPersonal {
                            track: saved.track,
                            quality: self.ui.config.preferred_quality,
                            cookie,
                        });
                    }
                }
                ChannelAction::OpenUi { tab } => {
                    if tab.as_deref() == Some("server") {
                        self.ui.main_tab = MainTab::Server;
                    }
                    let _ = host.mod_screen_open(MOD_ID);
                }
                ChannelAction::Notify { message, is_error } => {
                    self.ui.push_toast(message, is_error, now);
                }
            }
        }
    }

    fn execute_ui_action(&mut self, host: &mut dyn ClientHost, action: UiAction) {
        let now = now_ms();
        match action {
            UiAction::CloseScreen => {
                host.mod_screen_close(MOD_ID);
            }
            UiAction::TogglePlayPause => {
                if let Ok(mut eng) = self.audio.lock() {
                    if eng.is_actively_playing() {
                        eng.pause();
                    } else {
                        eng.resume();
                    }
                }
            }
            UiAction::TogglePlayMode => {
                self.ui.play_mode = self.ui.play_mode.next();
                self.ui.push_toast(format!("播放模式：{}", self.ui.play_mode.label()), false, now);
            }
            UiAction::NextTrack => {
                self.advance_personal_queue();
            }
            UiAction::PrevTrack => {
                if !self.ui.personal_queue.is_empty() && !self.server.joined {
                    let len = self.ui.personal_queue.len();
                    self.ui.personal_queue_index = (self.ui.personal_queue_index + len - 1) % len;
                    let prev = self.ui.personal_queue[self.ui.personal_queue_index].clone();
                    self.play_personal_track(prev);
                }
            }
            UiAction::SeekRatio(ratio) => {
                if self.server.joined {
                    self.ui.push_toast("全服频道进度由服务器统一同步", false, now);
                } else if let Ok(mut eng) = self.audio.lock() {
                    let target = ((eng.duration_ms() as f32) * ratio.clamp(0.0, 1.0)) as u64;
                    eng.seek_ms(target);
                }
            }
            UiAction::SetVolume(vol) => {
                self.ui.config.master_volume = vol.clamp(0.0, 2.0);
                if let Ok(mut eng) = self.audio.lock() {
                    eng.dsp.master_gain = self.ui.config.master_volume;
                }
            }
            UiAction::SetQuality(q) => {
                self.ui.config.preferred_quality = q;
                self.ui.popup = PlayerPopup::None;
                let _ = self.ui.config.save(&config_dir().join("config.json"));
            }
            UiAction::SetEqPreset(preset) => {
                self.ui.config.eq_preset = preset;
                self.ui.config.eq_custom_gains_db = preset.gains_db();
                if let Ok(mut eng) = self.audio.lock() {
                    eng.dsp.eq.apply_preset(preset);
                }
                let _ = self.ui.config.save(&config_dir().join("config.json"));
            }
            UiAction::SetEqBand { band, gain_db } => {
                if band < 10 {
                    let clamped = gain_db.clamp(-12.0, 12.0);
                    self.ui.config.eq_custom_gains_db[band] = clamped;
                    if let Ok(mut eng) = self.audio.lock() {
                        eng.dsp.eq.set_band_db(band, clamped);
                    }
                }
            }
            UiAction::ResetEq => {
                self.ui.config.eq_preset = EqPreset::Flat;
                self.ui.config.eq_custom_gains_db = [0.0; 10];
                if let Ok(mut eng) = self.audio.lock() {
                    eng.dsp.eq.apply_preset(EqPreset::Flat);
                }
                let _ = self.ui.config.save(&config_dir().join("config.json"));
            }
            UiAction::SetTuning(tuning) => {
                self.ui.current_tuning = tuning;
                if let Ok(mut eng) = self.audio.lock() {
                    eng.set_tuning(tuning, !self.server.joined);
                }
            }
            UiAction::SetAcoustics(ac) => {
                self.ui.config.acoustics = ac;
                if let Ok(mut eng) = self.audio.lock() {
                    eng.dsp.acoustics.preset = ac;
                }
                let _ = self.ui.config.save(&config_dir().join("config.json"));
            }
            UiAction::PlayPersonalTrack(track) => {
                if self.server.joined {
                    self.ui.modal = ModalState::PersonalPlayConfirm { pending_track: track };
                    return;
                }
                self.start_personal_playback(track);
            }
            UiAction::ConfirmPersonalPlay(track) => {
                self.ui.modal = ModalState::None;
                if self.server.joined {
                    let acts = self.server.leave_channel();
                    self.execute_channel_actions(host, acts);
                }
                self.start_personal_playback(track);
            }
            UiAction::EnqueuePersonalTrack(track) => {
                self.ui.modal = ModalState::None;
                if !self.ui.personal_queue.iter().any(|t| t.song == track.song) {
                    self.ui.personal_queue.push(track.clone());
                    self.ui.push_toast(format!("已加入队列：{}", track.title), false, now);
                } else {
                    self.ui.push_toast("该曲目已在播放队列中", false, now);
                }
            }
            UiAction::PlayQueueIndex(idx) => {
                if let Some(track) = self.ui.personal_queue.get(idx).cloned() {
                    self.ui.personal_queue_index = idx;
                    if self.server.joined {
                        self.ui.modal = ModalState::PersonalPlayConfirm { pending_track: track };
                    } else {
                        self.play_personal_track(track);
                    }
                }
            }
            UiAction::RemoveQueueIndex(idx) => {
                if idx < self.ui.personal_queue.len() {
                    self.ui.personal_queue.remove(idx);
                    if self.ui.personal_queue_index >= self.ui.personal_queue.len()
                        && !self.ui.personal_queue.is_empty()
                    {
                        self.ui.personal_queue_index = self.ui.personal_queue.len() - 1;
                    }
                }
            }
            UiAction::ClearQueue => {
                self.ui.personal_queue.clear();
                self.ui.personal_queue_index = 0;
            }
            UiAction::SearchPersonal { source, query } => {
                let cookie = self.credentials.cookie(source).map(str::to_owned);
                self.worker.submit(WorkerTask::SearchPersonal {
                    source,
                    query,
                    cookie,
                });
            }
            UiAction::LoadPersonalPlaylists => {
                if let Some(acc) = self.credentials.get(self.ui.active_source) {
                    self.worker.submit(WorkerTask::LoadPlaylists {
                        source: self.ui.active_source,
                        user_id: acc.user_id.clone(),
                        cookie: acc.cookie.clone(),
                    });
                } else {
                    self.ui.push_toast("请先扫码登录该音源以查看个人歌单", true, now);
                }
            }
            UiAction::OpenPersonalPlaylist { id, name } => {
                self.ui.active_playlist_name = name;
                self.ui.personal_view = PersonalView::PlaylistTracks;
                self.ui.reset_scroll();
                let cookie = self.credentials.cookie(self.ui.active_source).map(str::to_owned);
                self.worker.submit(WorkerTask::LoadPlaylistTracks {
                    source: self.ui.active_source,
                    playlist_id: id,
                    cookie,
                });
            }
            UiAction::LoadDailyRecommend => {
                if let Some(cookie) = self.credentials.cookie(self.ui.active_source) {
                    self.worker.submit(WorkerTask::LoadDailyRecommend {
                        source: self.ui.active_source,
                        cookie: cookie.to_owned(),
                    });
                } else {
                    self.ui.push_toast("请先扫码登录该音源以查看每日推荐", true, now);
                }
            }
            UiAction::LoadPersonalFm => {
                if let Some(cookie) = self.credentials.cookie(self.ui.active_source) {
                    self.worker.submit(WorkerTask::LoadPersonalFm {
                        source: self.ui.active_source,
                        cookie: cookie.to_owned(),
                    });
                } else {
                    self.ui.push_toast("请先扫码登录该音源以开启私人FM", true, now);
                }
            }
            UiAction::LoadCloudDisk => {
                if let Some(cookie) = self.credentials.cookie(self.ui.active_source) {
                    self.worker.submit(WorkerTask::LoadCloudDisk {
                        source: self.ui.active_source,
                        cookie: cookie.to_owned(),
                    });
                } else {
                    self.ui.push_toast("请先扫码登录以访问云盘", true, now);
                }
            }
            UiAction::StartPersonalQrLogin(source) => {
                self.ui.qr_status_text = "正在生成登录二维码...".to_owned();
                self.worker.submit(WorkerTask::StartQrLogin {
                    source,
                    for_server: false,
                });
            }
            UiAction::StartServerQrLogin(source) => {
                self.ui.qr_status_text = "正在生成全服 VIP 共享二维码...".to_owned();
                self.worker.submit(WorkerTask::StartQrLogin {
                    source,
                    for_server: true,
                });
            }
            UiAction::JoinServerChannel => {
                let acts = self.server.join_channel(None);
                self.execute_channel_actions(host, acts);
            }
            UiAction::LeaveServerChannel => {
                let acts = self.server.leave_channel();
                self.execute_channel_actions(host, acts);
            }
            UiAction::SearchServer { source, query } => {
                let acts = self.server.search(query, source, 0);
                self.execute_channel_actions(host, acts);
            }
            UiAction::RequestServerSong(song) => {
                self.ui.modal = ModalState::None;
                let acts = self.server.request_song(song);
                self.execute_channel_actions(host, acts);
            }
            UiAction::ConfirmServerFee => {
                let acts = self.server.confirm_active_quote();
                self.execute_channel_actions(host, acts);
            }
            UiAction::CancelServerFee => {
                let acts = self.server.cancel_active_quote();
                self.execute_channel_actions(host, acts);
            }
            UiAction::WithdrawServerEntry(entry_id) => {
                let acts = self.server.withdraw_entry(entry_id);
                self.execute_channel_actions(host, acts);
            }
            UiAction::VoteSkipServer => {
                let acts = self.server.vote_skip();
                self.execute_channel_actions(host, acts);
            }
            UiAction::RefreshServerAudio => {
                let acts = self.server.refresh_current_audio();
                self.execute_channel_actions(host, acts);
            }
            UiAction::ContributeServerAccount(source) => {
                if let Some(cookie) = self.credentials.cookie(source) {
                    let acts = self
                        .server
                        .contribute_account(source.as_str().to_owned(), cookie.to_owned());
                    self.execute_channel_actions(host, acts);
                }
            }
            UiAction::WithdrawServerAccount(source) => {
                let acts = self.server.withdraw_account(source.as_str().to_owned());
                self.execute_channel_actions(host, acts);
            }
            UiAction::SaveConfig => {
                let _ = self.ui.config.save(&config_dir().join("config.json"));
            }
        }
    }

    fn start_personal_playback(&mut self, track: TrackItem) {
        self.ui.modal = ModalState::None;
        if let Some(pos) = self.ui.personal_queue.iter().position(|t| t.song == track.song) {
            self.ui.personal_queue_index = pos;
        } else {
            self.ui.personal_queue.push(track.clone());
            self.ui.personal_queue_index = self.ui.personal_queue.len() - 1;
        }
        self.play_personal_track(track);
    }

    fn play_personal_track(&mut self, track: TrackItem) {
        self.ui.current_track_title = track.title.clone();
        self.ui.current_track_artist = track.artist.clone();
        self.ui.current_track_album = track.album.clone();
        if let Some(url) = &track.cover_url {
            self.worker.submit(WorkerTask::FetchCoverArt { url: url.clone() });
        }
        let cookie = self.credentials.cookie(track.song.source).map(str::to_owned);
        self.worker.submit(WorkerTask::ResolveAndDownloadPersonal {
            track,
            quality: self.ui.config.preferred_quality,
            cookie,
        });
    }

    fn apply_drag_position(&mut self, mx: f32, my: f32) {
        match self.ui.active_drag {
            DragTarget::SeekBar { rect } => {
                let ratio = ((mx - rect[0]) / rect[2].max(1.0)).clamp(0.0, 1.0);
                self.pending_actions.push(UiAction::SeekRatio(ratio));
            }
            DragTarget::VolumeBar { rect } => {
                let ratio = ((mx - rect[0]) / rect[2].max(1.0)).clamp(0.0, 1.0);
                self.pending_actions.push(UiAction::SetVolume(ratio * 2.0));
            }
            DragTarget::EqBand { band, rect } => {
                let norm = (1.0 - ((my - rect[1]) / rect[3].max(1.0))).clamp(0.0, 1.0);
                let db = norm * 24.0 - 12.0;
                self.pending_actions.push(UiAction::SetEqBand { band, gain_db: db });
            }
            DragTarget::ScrollList => {
                let dy = my - self.ui.last_pointer_pos[1];
                self.ui.scroll_offset = (self.ui.scroll_offset - dy).clamp(0.0, self.ui.scroll_max);
                self.ui.scroll_velocity = -dy * 0.85;
            }
            DragTarget::None => {}
        }
        self.ui.last_pointer_pos = [mx, my];
    }

    fn drain_worker_events(&mut self, host: &mut dyn ClientHost) {
        let now = now_ms();
        for ev in self.worker.drain_events() {
            match ev {
                WorkerEvent::ServerAudioReady {
                    song_key,
                    audio,
                    start_pos_ms,
                    lyrics,
                    is_prefetch,
                    ..
                } => {
                    if let Ok(mut eng) = self.audio.lock() {
                        eng.prefetch.insert(song_key.clone(), Arc::clone(&audio));
                        if !is_prefetch {
                            eng.load_track(song_key, audio, start_pos_ms, false);
                        }
                    }
                    if !is_prefetch {
                        if let Some(doc) = lyrics {
                            self.ui.current_lyrics = doc;
                        }
                        if let Some(np) = &self.server.snapshot.now_playing {
                            self.ui.current_track_title = np.track.title.clone();
                            self.ui.current_track_artist = np.track.artist.clone();
                            self.ui.current_track_album = np.track.album.clone();
                            if let Some(url) = &np.track.cover_url {
                                self.worker.submit(WorkerTask::FetchCoverArt { url: url.clone() });
                            }
                        }
                    }
                }
                WorkerEvent::PersonalAudioReady {
                    track,
                    audio,
                    lyrics,
                } => {
                    if let Ok(mut eng) = self.audio.lock() {
                        eng.load_track(track.song.key(), audio, 0, true);
                        self.ui.current_tuning = eng.dsp.time_pitch.tuning;
                    }
                    self.ui.current_lyrics = lyrics;
                    self.ui.current_track_title = track.title;
                    self.ui.current_track_artist = track.artist;
                    self.ui.current_track_album = track.album;
                }
                WorkerEvent::PersonalTracksLoaded { tracks } => {
                    self.ui.personal_tracks = tracks;
                    self.ui.reset_scroll();
                }
                WorkerEvent::PersonalPlaylistsLoaded { playlists } => {
                    self.ui.personal_playlists = playlists;
                    self.ui.reset_scroll();
                }
                WorkerEvent::QrLoginStarted {
                    session,
                    for_server,
                } => {
                    self.ui.qr_last_poll_ms = now;
                    self.ui.qr_status_text = "请使用对应音乐 App 扫描上方二维码".to_owned();
                    self.ui.modal = ModalState::QrLogin {
                        session,
                        for_server,
                    };
                }
                WorkerEvent::QrLoginPolled {
                    source,
                    status,
                    for_server,
                } => match status {
                    QrPollStatus::Waiting => {
                        self.ui.qr_status_text = "等待扫码中...".to_owned();
                    }
                    QrPollStatus::Scanned => {
                        self.ui.qr_status_text = "已扫码，请在手机端点击确认登录".to_owned();
                    }
                    QrPollStatus::Authorized {
                        cookie,
                        nickname,
                        user_id,
                        is_vip,
                    } => {
                        self.credentials.set(AccountProfile {
                            source,
                            user_id,
                            nickname: nickname.clone(),
                            avatar_url: None,
                            is_vip,
                            cookie: cookie.clone(),
                            updated_at_ms: now as i64,
                        });
                        let _ = self.credentials.save(&config_dir().join("credentials.json"));
                        self.ui.modal = ModalState::None;
                        self.ui.push_toast(
                            format!("已登录 {} ({nickname})", source.display_name()),
                            false,
                            now,
                        );
                        if for_server {
                            let acts = self
                                .server
                                .contribute_account(source.as_str().to_owned(), cookie);
                            self.execute_channel_actions(host, acts);
                        }
                    }
                    QrPollStatus::Expired => {
                        self.ui.modal = ModalState::None;
                        self.ui.push_toast("二维码已过期，请重新打开登录", true, now);
                    }
                    QrPollStatus::Failed(msg) => {
                        self.ui.qr_status_text = format!("登录失败: {msg}");
                        self.ui.push_toast(format!("登录失败: {msg}"), true, now);
                    }
                },
                WorkerEvent::CoverArtReady {
                    width,
                    height,
                    rgba,
                } => {
                    if self.ui.config.dynamic_cover_accent {
                        let accent = extract_accent_from_rgba(&rgba);
                        self.ui.palette = ThemePalette::with_accent(accent);
                    }
                    if let Ok(tex_id) = Identifier::from_parts(MOD_ID, "current_cover") {
                        let res = if self.cover_texture_ready {
                            host.update_dynamic_texture(&tex_id, width, height, &rgba)
                        } else {
                            host.create_dynamic_texture(&tex_id, width, height, &rgba)
                        };
                        if res.is_ok() {
                            self.cover_texture_ready = true;
                            self.ui.current_track_cover_sprite = Some(COVER_TEXTURE_ID.to_owned());
                        }
                    }
                }
                WorkerEvent::Error(msg) => {
                    self.ui.push_toast(msg, true, now);
                }
            }
        }
    }
}

static RUNTIME: OnceLock<Mutex<ModRuntime>> = OnceLock::new();

fn runtime() -> &'static Mutex<ModRuntime> {
    RUNTIME.get_or_init(|| Mutex::new(ModRuntime::new()))
}

#[derive(Default)]
pub struct MineKuMusicMod;

#[mod_api::horizon_mod]
impl Hooks for MineKuMusicMod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        r.add_raw_payload(PayloadId(CHANNEL.to_owned()), None);

        r.register_key_mapping(
            KeyRegistration::new(KEY_OPEN_PLAYER, "key.keyboard.m")
                .label("打开 MineKUmusic 音乐播放器")
                .category("MineKUmusic"),
        );

    }

    fn register_gui_layers(
        &self,
        _context: &RegistrationContext,
        event: &mut RegisterGuiLayersEvent<'_>,
    ) {
        event.layers.push(GuiLayer {
            id: HUD_LAYER_ID.to_owned(),
            placement: GuiLayerPlacement::AboveAll,
        });
    }

    fn client_setup(&self, host: &mut dyn ClientHost, _event: &mut ClientSetupEvent) {
        if let Ok(mut rt) = runtime().lock() {
            rt.start_audio_feeder(host);
        }
    }

    fn client_player_logging_in(
        &self,
        host: &mut dyn ClientHost,
        _event: &mut ClientPlayerLoggingInEvent,
    ) {
        if let Ok(mut rt) = runtime().lock() {
            rt.assembler.clear();
            let acts = rt.server.on_server_login(now_ms());
            rt.execute_channel_actions(host, acts);
        }
    }

    fn client_player_logging_out(
        &self,
        host: &mut dyn ClientHost,
        _event: &mut ClientPlayerLoggingOutEvent,
    ) {
        if let Ok(mut rt) = runtime().lock() {
            rt.assembler.clear();
            let acts = rt.server.on_server_logout();
            rt.execute_channel_actions(host, acts);
        }
    }

    fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        let Some(payload) = &event.packet.custom_payload else {
            return;
        };
        if payload.channel != CHANNEL {
            return;
        }
        if let Ok(mut rt) = runtime().lock() {
            let ns = now_nanos();
            let ms = now_ms();
            if let Ok(Some(msg_bytes)) = rt.assembler.accept(&payload.data, ns as u64) {
                if let Ok(env) = decode_envelope(&msg_bytes) {
                    if let Ok(s2c) = env.into_s2c() {
                        let local_pos = rt.audio.lock().ok().map(|e| e.position_ms());
                        let acts = rt.server.handle_s2c(s2c, ms, ns, local_pos);
                        rt.execute_channel_actions(host, acts);
                    }
                }
            }
        }
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPreEvent) {
        if let Ok(mut rt) = runtime().lock() {
            if rt.pending_open_screen {
                rt.pending_open_screen = false;
                let _ = host.mod_screen_open(MOD_ID);
            }
            if rt.pending_close_screen {
                rt.pending_close_screen = false;
                host.mod_screen_close(MOD_ID);
            }

            let queued: Vec<UiAction> = rt.pending_actions.drain(..).collect();
            for act in queued {
                rt.execute_ui_action(host, act);
            }

            rt.drain_worker_events(host);

            // Sync playback telemetry, 16-band spectrum, and personal track auto-advance
            let (pos_ms, dur_ms, playing, spectrum, ended) = rt
                .audio
                .lock()
                .map(|mut e| {
                    (
                        e.position_ms(),
                        e.duration_ms(),
                        e.is_actively_playing(),
                        e.spectrum_bars(),
                        e.take_ended_flag(),
                    )
                })
                .unwrap_or((0, 0, false, [0.0; 16], false));
            rt.ui.position_ms = pos_ms;
            rt.ui.duration_ms = dur_ms;
            rt.ui.is_playing = playing;
            rt.ui.spectrum_bars = spectrum;

            if ended && !rt.server.joined {
                rt.advance_personal_queue();
            }

            let ms = now_ms();
            rt.ui.tick_toast(ms);
            rt.ui.tick_scroll();
            let lyric_title = rt.ui.current_track_title.clone();
            let lyric_lines = rt.ui.current_lyrics.clone();
            rt.ui.lyric_anim.tick(
                ms,
                &lyric_title,
                &lyric_lines,
                pos_ms,
                playing,
                &spectrum,
            );

            // Automatic 2-second QR login polling while QR modal is open
            if let ModalState::QrLogin { session, for_server } = &rt.ui.modal {
                if ms.saturating_sub(rt.ui.qr_last_poll_ms) >= QR_POLL_INTERVAL_MS {
                    let s = session.clone();
                    let fs = *for_server;
                    rt.ui.qr_last_poll_ms = ms;
                    rt.worker.submit(WorkerTask::PollQrLogin {
                        session: s,
                        for_server: fs,
                    });
                }
            }

            let acts = rt.server.tick(ms, now_nanos(), Some(pos_ms));
            if !acts.is_empty() {
                rt.execute_channel_actions(host, acts);
            }
        }
    }

    fn key_mapping_pre(
        &self,
        host: &mut dyn ClientHost,
        event: &mut KeyMappingPreEvent<'_>,
    ) -> Flow {
        if event.pressed
            && (event.mapping == KEY_OPEN_PLAYER
                || event.mapping == format!("{MOD_ID}:{KEY_OPEN_PLAYER}"))
        {
            if host.mod_screen() == Some(MOD_ID) {
                host.mod_screen_close(MOD_ID);
            } else {
                let _ = host.mod_screen_open(MOD_ID);
            }
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn client_chat(
        &self,
        host: &mut dyn ClientHost,
        event: &mut mod_api::ClientChatEvent<'_>,
    ) -> Flow {
        let text = event.message.trim();
        if text.eq_ignore_ascii_case("music")
            || text.eq_ignore_ascii_case("/music")
            || text.eq_ignore_ascii_case("/minekumusic")
            || text == "音乐"
        {
            if host.mod_screen() == Some(MOD_ID) {
                host.mod_screen_close(MOD_ID);
            } else {
                let _ = host.mod_screen_open(MOD_ID);
            }
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn music(&self, _host: &dyn ClientHost, event: &mut MusicEvent<'_>) {
        if let Ok(rt) = runtime().lock() {
            if rt.ui.config.suppress_vanilla_bgm {
                let playing = rt
                    .audio
                    .lock()
                    .map(|e| e.is_actively_playing())
                    .unwrap_or(false);
                if playing {
                    *event.music = None;
                    event.volume = 0.0;
                }
            }
        }
    }

    fn gui_layer_draw(&self, host: &dyn ClientHost, event: &mut GuiLayerDrawEvent<'_>) {
        if event.layer != HUD_LAYER_ID || host.mod_screen() == Some(MOD_ID) {
            return;
        }
        if let Ok(rt) = runtime().lock() {
            let mut canvas = HorizonCanvas { draw: event.draw };
            render_hud(&mut canvas, &rt.ui, &rt.server);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if let Ok(mut rt) = runtime().lock() {
            if host.mod_screen() == Some(MOD_ID) {
                let ms = now_ms();
                let ModRuntime { ui, server, .. } = &mut *rt;
                let hits = {
                    let mut canvas = HorizonCanvas { draw: event.draw };
                    render_screen(&mut canvas, ui, server, ms)
                };
                rt.last_hits = hits;
            } else if event.screen.id == "title" {
                let mut canvas = HorizonCanvas { draw: event.draw };
                render_main_menu_widget(&mut canvas, &rt.ui);
            }
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let [mx, my] = event.screen.mouse;
        if let Ok(mut rt) = runtime().lock() {
            rt.ui.search_focused = false;
            rt.ui.pointer_down_at_ms = Some(now_ms());
            rt.ui.pointer_down_pos = [mx, my];
            rt.ui.last_pointer_pos = [mx, my];
            rt.ui.active_drag = DragTarget::None;

            let hit = rt.last_hits.iter().rev().find(|h| h.contains(mx, my)).cloned();
            if let Some(zone) = hit {
                match zone.action {
                    HitAction::SeekBar { rect } => {
                        rt.ui.active_drag = DragTarget::SeekBar { rect };
                        rt.apply_drag_position(mx, my);
                    }
                    HitAction::VolumeBar { rect } => {
                        rt.ui.active_drag = DragTarget::VolumeBar { rect };
                        rt.apply_drag_position(mx, my);
                    }
                    HitAction::EqBandSlider { band, rect } => {
                        rt.ui.active_drag = DragTarget::EqBand { band, rect };
                        rt.apply_drag_position(mx, my);
                    }
                    HitAction::AdjustSpeed(delta) => {
                        let mut t = rt.ui.current_tuning;
                        t.speed = (t.speed + delta).clamp(0.5, 2.0);
                        rt.pending_actions.push(UiAction::SetTuning(t));
                    }
                    HitAction::AdjustPitch(delta) => {
                        let mut t = rt.ui.current_tuning;
                        t.pitch_semitones = (t.pitch_semitones + delta).clamp(-12, 12);
                        rt.pending_actions.push(UiAction::SetTuning(t));
                    }
                    HitAction::ResetTuning => {
                        rt.pending_actions.push(UiAction::SetTuning(PerSongTuning::default()));
                    }
                    HitAction::SwitchMainTab(t) => {
                        rt.ui.main_tab = t;
                        rt.ui.reset_scroll();
                    }
                    HitAction::SwitchSource(s) => {
                        rt.ui.active_source = s;
                        rt.ui.config.preferred_source = s;
                    }
                    HitAction::SwitchPersonalView(v) => {
                        rt.ui.personal_view = v;
                        rt.ui.reset_scroll();
                        match v {
                            PersonalView::Playlists => {
                                rt.pending_actions.push(UiAction::LoadPersonalPlaylists);
                            }
                            PersonalView::DailyRecommend => {
                                rt.pending_actions.push(UiAction::LoadDailyRecommend);
                            }
                            PersonalView::PersonalFm => {
                                rt.pending_actions.push(UiAction::LoadPersonalFm);
                            }
                            PersonalView::CloudDisk => {
                                rt.pending_actions.push(UiAction::LoadCloudDisk);
                            }
                            _ => {}
                        }
                    }
                    HitAction::SwitchServerTab(t) => {
                        rt.ui.server_tab = t;
                        rt.ui.reset_scroll();
                    }
                    HitAction::SwitchSettingsCategory(c) => {
                        rt.ui.settings_category = c;
                        rt.ui.reset_scroll();
                    }
                    HitAction::FocusSearch => rt.ui.search_focused = true,
                    HitAction::TriggerSearch => {
                        let q = rt.ui.search_input.trim().to_owned();
                        if !q.is_empty() {
                            if rt.ui.main_tab == MainTab::Server {
                                let src = rt.ui.active_source.as_str().to_owned();
                                rt.pending_actions.push(UiAction::SearchServer {
                                    source: src,
                                    query: q,
                                });
                            } else {
                                let src = rt.ui.active_source;
                                rt.ui.personal_view = PersonalView::Search;
                                rt.pending_actions.push(UiAction::SearchPersonal {
                                    source: src,
                                    query: q,
                                });
                            }
                        }
                    }
                    HitAction::TogglePopup(p) => {
                        rt.ui.popup = if rt.ui.popup == p {
                            PlayerPopup::None
                        } else {
                            p
                        };
                    }
                    HitAction::OpenTrackMenu(idx) => {
                        if let Some(track) = rt.ui.personal_tracks.get(idx).cloned() {
                            rt.ui.modal = ModalState::TrackContextMenu { track };
                        }
                    }
                    HitAction::Dispatch(act) => rt.pending_actions.push(act),
                    HitAction::ToggleConfigFlag(flag) => {
                        match flag {
                            "dynamic_cover_accent" => {
                                rt.ui.config.dynamic_cover_accent = !rt.ui.config.dynamic_cover_accent;
                            }
                            "suppress_vanilla_bgm" => {
                                rt.ui.config.suppress_vanilla_bgm = !rt.ui.config.suppress_vanilla_bgm;
                            }
                            "loudness_normalization" => {
                                rt.ui.config.loudness_normalization = !rt.ui.config.loudness_normalization;
                                if let Ok(mut eng) = rt.audio.lock() {
                                    eng.dsp.normalizer.enabled = rt.ui.config.loudness_normalization;
                                }
                            }
                            "song_card" => {
                                rt.ui.config.hud.song_card_enabled = !rt.ui.config.hud.song_card_enabled;
                            }
                            "dynamic_island" => {
                                rt.ui.config.hud.dynamic_island_enabled = !rt.ui.config.hud.dynamic_island_enabled;
                            }
                            "main_menu_widget" => {
                                rt.ui.config.hud.main_menu_widget_enabled = !rt.ui.config.hud.main_menu_widget_enabled;
                            }
                            "side_cockpit" => {
                                rt.ui.config.hud.side_cockpit_enabled = !rt.ui.config.hud.side_cockpit_enabled;
                            }
                            "side_cockpit_right" => {
                                rt.ui.config.hud.side_cockpit_right = !rt.ui.config.hud.side_cockpit_right;
                            }
                            "text_flash" => {
                                rt.ui.config.hud.text_flash_enabled = !rt.ui.config.hud.text_flash_enabled;
                            }
                            "word_pop" => {
                                rt.ui.config.hud.word_pop_enabled = !rt.ui.config.hud.word_pop_enabled;
                            }
                            "lyric_glow" => {
                                rt.ui.config.hud.lyric_glow_enabled = !rt.ui.config.hud.lyric_glow_enabled;
                            }
                            "lyric_wiggle" => {
                                rt.ui.config.hud.lyric_wiggle_enabled = !rt.ui.config.hud.lyric_wiggle_enabled;
                            }
                            "cockpit_lyrics" => {
                                rt.ui.config.hud.cockpit_lyrics_enabled = !rt.ui.config.hud.cockpit_lyrics_enabled;
                            }
                            "world_3d_lyrics" => {
                                rt.ui.config.hud.world_3d_lyrics_enabled = !rt.ui.config.hud.world_3d_lyrics_enabled;
                            }
                            "lyric_translation" => {
                                rt.ui.config.hud.show_lyric_translation = !rt.ui.config.hud.show_lyric_translation;
                            }
                            "mobile_touch_mode" => {
                                rt.ui.config.mobile_touch_mode = !rt.ui.config.mobile_touch_mode;
                            }
                            "auto_join_server" => {
                                rt.ui.config.auto_join_server_channel = !rt.ui.config.auto_join_server_channel;
                            }
                            _ => {}
                        }
                        rt.pending_actions.push(UiAction::SaveConfig);
                    }
                    HitAction::AdjustFontScale(delta) => {
                        rt.ui.config.font_scale = (rt.ui.config.font_scale + delta).clamp(0.80, 1.20);
                        rt.pending_actions.push(UiAction::SaveConfig);
                    }
                    HitAction::CycleCockpitColorMode => {
                        rt.ui.config.hud.cockpit_color_mode = rt.ui.config.hud.cockpit_color_mode.next();
                        rt.pending_actions.push(UiAction::SaveConfig);
                    }
                    HitAction::CloseModal => rt.ui.modal = ModalState::None,
                }
            } else {
                // Start touch/mouse kinetic list drag when pressing empty scrollable content
                rt.ui.active_drag = DragTarget::ScrollList;
                rt.ui.scroll_velocity = 0.0;
            }
        }
        Flow::Cancel
    }

    fn screen_mouse_dragged_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let [mx, my] = event.screen.mouse;
        if let Ok(mut rt) = runtime().lock() {
            rt.ui.pointer_dragging = true;
            rt.apply_drag_position(mx, my);
        }
        Flow::Cancel
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        _event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        if let Ok(mut rt) = runtime().lock() {
            if matches!(rt.ui.active_drag, DragTarget::EqBand { .. } | DragTarget::VolumeBar { .. }) {
                rt.pending_actions.push(UiAction::SaveConfig);
            }
            rt.ui.active_drag = DragTarget::None;
            rt.ui.pointer_dragging = false;
            rt.ui.pointer_down_at_ms = None;
        }
        Flow::Cancel
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        if let Ok(mut rt) = runtime().lock() {
            rt.ui.scroll_velocity -= (event.scroll[1] as f32) * 14.0;
        }
        Flow::Cancel
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        if let Ok(mut rt) = runtime().lock() {
            if let Some(act) = rt.ui.handle_key_input(event.key) {
                rt.pending_actions.push(act);
            }
        }
        Flow::Cancel
    }

    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        if let Ok(mut rt) = runtime().lock() {
            rt.ui.handle_char_input(event.c);
        }
        Flow::Cancel
    }

    fn screen_closing(&self, host: &dyn ClientHost, _event: &mut ScreenClosingEvent<'_>) {
        if host.mod_screen() == Some(MOD_ID) {
            if let Ok(mut rt) = runtime().lock() {
                rt.ui.search_focused = false;
                rt.ui.popup = PlayerPopup::None;
                rt.ui.active_drag = DragTarget::None;
            }
        }
    }

    fn render_level_stage(&self, _host: &dyn ClientHost, event: &mut RenderLevelStageEvent<'_>) {
        if event.stage != RenderLevelStage::AfterLevel {
            return;
        }
        if let Ok(rt) = runtime().lock() {
            let lines = compute_world_lyrics(&rt.ui, event.view.camera, 0.0);
            for line in lines {
                let mut wt = WorldText::new(line.position, line.text, line.color, WorldDepth::Tested);
                wt.scale = line.scale;
                wt.background = true;
                let _ = event.draw.text(&wt);
            }
        }
    }

    fn client_stopping(&self, _host: &mut dyn ClientHost, _event: &mut ClientStoppingEvent) {
        if let Ok(mut rt) = runtime().lock() {
            let _ = rt.ui.config.save(&config_dir().join("config.json"));
            let _ = rt.credentials.save(&config_dir().join("credentials.json"));
            rt.stop_audio_feeder();
        }
    }
}
