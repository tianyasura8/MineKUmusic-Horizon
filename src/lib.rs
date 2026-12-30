//! MineKUmusic → Horizon (Rust Minecraft 26.3) 原生模组移植。
//!
//! 阶段二骨架已实现并可独立运行：
//! - 官方 `horizon_mod` 入口、模组按键绑定（默认 `M`，可在游戏 Controls 菜单改键）；
//! - `dangomusic:channel` 与 `dangomusic:party` 原始插件通道声明（兼容 Paper/Folia/Velocity 服务端插件，
//!   无需对端安装 Horizon 模组），入站原始字节按通道有界缓存；
//! - 后台工作线程池 + 非阻塞有界主线程事件总线 + 任务取消令牌（主线程零网络 / 零文件 I/O）；
//! - 与上游完全兼容的 `config/dangomusic/config.json` 读写、第 3 tick 模块开关恢复、
//!   85 个 `@ModuleValue` 设置项的类型/范围清洗、`.tmp` 原子写盘与文本去重跳过；
//! - 可通过点击实时切换模块开关、带平滑动画的 `Mod Screen` 骨架界面，以及原版 BGM 联动钩子。
//!
//! 阶段三 M1 已完成（`music` / `lyric` 模块）：
//! - 跨音源 `Track`（含网易云 simpleSong/ar/dt 云盘兼容解析）、`Playlist`、`Artist`、`MusicSource`、音质降档链；
//! - `stable_id`（SHA-256）与 `hash33`（UTF-16 码元）与上游一致；派对曲目安全编解码（长度/ID 校验）；
//! - 队列状态机（`insertNext`/`enqueue`/`growQueue`/取模循环）与配置运行时热同步快照；
//! - 完整歌词引擎：LRC / YRC（含漂移修复与翻译对齐）/ KRC（XOR+zlib+type1翻译）/ QRC（上游非标准 DES+zlib+XML）
//!   解析、`LyricSplit` 中日韩分行、逐字/词时间轴计算与二分当前行定位；
//! - 线程局部歌单加载进度与部分结果交付（RAII 作用域防泄漏，panic 隔离）。
//!
//! 其余业务模块（全服/派对网络、完整多页面 UI 与 3D 歌词）
//! 在阶段三后续子模块按确认的路线图逐模块接入。

pub mod audio;
pub mod app_event;
mod bus;
mod config;
pub mod sources;
pub mod error;
pub mod lyric;
pub mod music;
mod module_state;
mod network;
mod ui;
mod workers;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use mod_api::{HostBlockStates, 
    ClientDisconnectingEvent, ClientHost, ClientPacketEvent, ClientStoppingEvent, ClientTickPreEvent, Flow, Hooks,
    InputKeyEvent, KeyAction, KeyRegistration, MusicEvent, Registrar, RegistrationContext,
    ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent, ScreenRenderPostEvent,
};

pub const MOD_ID: &str = "minekumusic";
pub const KEY_OPEN_ID: &str = "open_music";
pub const KEY_OPEN_DEFAULT: &str = "key.keyboard.m";

const MAX_INBOX_DRAIN_PER_TICK: usize = 256;

struct MainState {
    config: config::runtime::ConfigController,
    music_settings: music::settings::MusicSettingsState,
    modules: module_state::ModuleRegistry,
    inbox_rx: bus::InboxReceiver<app_event::WorkerEvent>,
    inbound: network::InboundBuffer,
    ui_visual: ui::UiVisualState,
    ui_layout: ui::PanelLayout,
    sources_service: sources::service::SourceService,
    room_sampler: audio::env::RoomSampler,
    env_ctx: audio::env::ListenerEnvironment,
    tick: u64,
    translated: bool,
    server_music: network::server_music::ServerMusic,
    server_connection_present: bool,
    ui_open_pending: bool,
}

struct SharedCore {
    main: Mutex<MainState>,
    pool: workers::WorkerPool<app_event::WorkerEvent>,
    inbox_tx: bus::InboxSender<app_event::WorkerEvent>,
    instance_dir: OnceLock<PathBuf>,
    /// 音频播放引擎启动后由播放控制模块置 true，`music` 钩子据此淡出原版 BGM。
    playback_active: AtomicBool,
    applied_player_settings_rev: std::sync::atomic::AtomicU64,
    in_world: AtomicBool,
    player: audio::MusicPlayerHandle,
    /// 界面内按钮 / 热键在只读 host 的屏幕钩子中置位，下一客户端 tick 由 `&mut dyn ClientHost` 关闭界面。
    pending_close: AtomicBool,
    shutdown_started: AtomicBool,
}

impl SharedCore {
    fn new() -> Self {
        let (inbox_tx, inbox_rx) = bus::bounded_channel::<app_event::WorkerEvent>(1024);
        let pool = workers::WorkerPool::new("minekumusic-bg", 4, 256, inbox_tx.clone())
            .unwrap_or_else(|_| workers::WorkerPool::disabled());

        Self {
            main: Mutex::new(MainState {
                config: config::runtime::ConfigController::new(),
                music_settings: music::settings::MusicSettingsState::default(),
                modules: module_state::ModuleRegistry::new(),
                inbox_rx,
                inbound: network::InboundBuffer::new(),
                ui_visual: ui::UiVisualState::default(),
                ui_layout: ui::compute_layout(854.0, 480.0),
                sources_service: sources::service::SourceService::new(),
                room_sampler: audio::env::RoomSampler::default(),
                env_ctx: audio::env::ListenerEnvironment::default(),
                tick: 0,
                translated: false,
                server_music: network::server_music::ServerMusic::new(),
                server_connection_present: false,
                ui_open_pending: false,
            }),
            pool,
            inbox_tx,
            instance_dir: OnceLock::new(),
            playback_active: AtomicBool::new(false),
            applied_player_settings_rev: std::sync::atomic::AtomicU64::new(0),
            in_world: AtomicBool::new(false),
            player: audio::MusicPlayerHandle::new_default(),
            pending_close: AtomicBool::new(false),
            shutdown_started: AtomicBool::new(false),
        }
    }

    fn lock_main(&self) -> MutexGuard<'_, MainState> {
        self.main.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ensure_store_from_instance(&self, instance_dir: PathBuf) {
        let dir = self.instance_dir.get_or_init(|| instance_dir);
        // M2：凭据、账号 JSON、网易云 cookie 与酷狗设备文件统一放在游戏实例的 music_data 目录内。
        let music_data = dir.join("music_data");
        sources::credential::CredentialStore::set_user_dir_override(music_data.clone());
        let accounts = sources::accounts::global_accounts();
        accounts.set_dir(music_data);
        let mut guard = self.lock_main();
        guard.server_music.set_settings_file(dir.join("server-music.properties"));
        guard.sources_service.warm_account_cache(&self.pool, &self.inbox_tx);
        let store = config::store::ConfigStore::new(dir);
        guard.config.attach_store(store);
    }
}

impl Default for MineKumusicMod {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MineKumusicMod {
    core: Arc<SharedCore>,
}

/// 非宏块辅助实现：`#[mod_api::horizon_mod]` 只标注下方 `impl Hooks`，避免辅助函数被误注册为钩子。
impl MineKumusicMod {
    pub fn new() -> Self {
        Self {
            core: Arc::new(SharedCore::new()),
        }
    }

    fn apply_translations(&self, host: &dyn ClientHost) {
        let en = vec![
            ("key.minekumusic.open".to_owned(), "Open MineKUmusic".to_owned()),
            ("key.minekumusic.category".to_owned(), "MineKUmusic".to_owned()),
        ];
        let zh = vec![
            (
                "key.minekumusic.open".to_owned(),
                "打开 MineKUmusic 音乐界面".to_owned(),
            ),
            ("key.minekumusic.category".to_owned(), "MineKUmusic".to_owned()),
        ];
        let ok_en = host.set_translations("en_us", &en).is_some();
        let ok_zh = host.set_translations("zh_cn", &zh).is_some();
        if ok_en && ok_zh {
            self.core.lock_main().translated = true;
        }
    }

    fn current_open_binding(&self, host: &dyn ClientHost) -> (String, u32) {
        if let Some(bind) = host
            .all_keybinds()
            .into_iter()
            .find(|k| k.owner == MOD_ID && k.id == KEY_OPEN_ID)
        {
            return (bind.key, bind.modifiers);
        }
        (KEY_OPEN_DEFAULT.to_owned(), 0)
    }

    fn is_our_screen(&self, host: &dyn ClientHost) -> bool {
        host.mod_screen() == Some(MOD_ID)
    }

    fn handle_tick(&self, host: &mut dyn ClientHost) {
        let translated = self.core.lock_main().translated;
        if !translated {
            self.apply_translations(host);
        }

        // `instance_dir()` 是 WorldOnly；正常路径已在 register 时通过 `cx.instance_dir()` 拿到。
        // 这里兜底：仅当确认已进入世界（`local_selected_slot` 为 Some，属 ClientSetup）时才调用。
        if self.core.instance_dir.get().is_none() && host.local_selected_slot().is_some() {
            let dir = host.instance_dir();
            self.core.ensure_store_from_instance(dir);
        }

        if self.core.pending_close.swap(false, Ordering::AcqRel) {
            host.mod_screen_close(MOD_ID);
        }

        let pool = &self.core.pool;
        let inbox_tx = &self.core.inbox_tx;
        {
        let mut guard = self.core.lock_main();
        guard.tick = guard.tick.saturating_add(1);
        let tick = guard.tick;

        let MainState {
            config,
            music_settings,
            modules,
            inbox_rx,
            sources_service,
            ui_visual: _,
            ..
        } = &mut *guard;

        // 主线程每 tick 限量 drain（<=256），仅更新内存状态，绝不做网络或文件 I/O。
        let mut events = Vec::new();
        inbox_rx.drain(MAX_INBOX_DRAIN_PER_TICK, |ev| events.push(ev));
        for ev in events {
            match ev {
                app_event::WorkerEvent::Source(sev) => sources_service.handle_event(*sev),
                other => config.handle_event(other, tick, pool, inbox_tx, modules),
            }
        }
        config.on_tick(tick, pool, inbox_tx, modules);
        // M1 配置热同步：ConfigTree 值变化时更新音乐/歌词运行时快照并递增 revision（O(1) 纯内存比较）。
        music_settings.sync_from_tree(config.tree());
        // 阶段二暂无音频解码器，但为后续 HUD 律动预留空转取出点，保证队列不会堆积陈旧事件。
        let _ = modules.drain_transitions();
        }
        self.service_player_main_thread(host);
        self.service_server_music_main_thread(host);
    }

    fn service_server_music_main_thread(&self, host: &dyn ClientHost) {
        let in_world = self.core.in_world.load(Ordering::Acquire);
        let (server_present, can_send) = if in_world {
            let session_ok = host.client_session().client_server().is_some();
            let chan = mod_api::PayloadId(network::MUSIC_CHANNEL.to_owned());
            (session_ok, session_ok && host.has_channel(&chan))
        } else {
            (false, false)
        };
        let chan = mod_api::PayloadId(network::MUSIC_CHANNEL.to_owned());
        let outbound: Vec<Vec<u8>>;
        {
            let mut guard = self.core.lock_main();
            if server_present {
                if !guard.server_connection_present {
                    guard.server_music.connection_opened();
                    guard.server_connection_present = true;
                }
                let ready = guard.server_music.transport_ready();
                if can_send && !ready {
                    guard.server_music.play_ready(network::protocol::monotonic_ms());
                } else if !can_send && ready {
                    guard.server_music.configuration_phase();
                }
                for _ in 0..64 {
                    let Some(frame) = guard.inbound.pop(network::MUSIC_CHANNEL) else { break };
                    guard.server_music.receive(&frame, &self.core.player);
                }
                guard.server_music.tick(&self.core.player);
            } else if guard.server_connection_present || guard.server_music.connected || guard.server_music.joined {
                guard.server_music.disconnected(&self.core.player);
                guard.server_connection_present = false;
            }
            if guard.server_music.consume_menu_request(network::protocol::monotonic_ms()) {
                guard.ui_open_pending = true;
            }
            if let Some((path, content)) = guard.server_music.take_settings_write() {
                let (pool_path, pool_content) = (path.clone(), content.clone());
                let submit_res = self.core.pool.submit(move |_ctx| {
                    if let Some(parent) = pool_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let tmp = pool_path.with_extension("properties.tmp");
                    std::fs::write(&tmp, &pool_content)?;
                    std::fs::rename(&tmp, &pool_path)?;
                    Ok(())
                });
                if submit_res.is_err() {
                    let _ = std::thread::Builder::new()
                        .name("minekumusic-settings".to_owned())
                        .spawn(move || {
                            if let Some(parent) = path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let tmp = path.with_extension("properties.tmp");
                            if std::fs::write(&tmp, &content).is_ok() {
                                let _ = std::fs::rename(&tmp, &path);
                            }
                        });
                }
            }
            outbound = guard.server_music.drain_outbox(64);
        }
        for frame in outbound {
            if host.queue_payload_to_server(&chan, mod_api::PayloadBytes(frame)).is_err() {
                break;
            }
        }
    }

    fn service_player_main_thread(&self, host: &mut dyn ClientHost) {
        self.core.player.service_main_thread(host);
        let snap_opt = self.core.lock_main().music_settings.snapshot.clone();
        let rev = self.core.lock_main().music_settings.revision;
        if rev != 0 && rev != self.core.applied_player_settings_rev.load(Ordering::Acquire) {
            if let Some(snap) = snap_opt.as_ref() {
                self.core.player.set_volume(snap.volume);
                self.core.player.set_shuffle(snap.shuffle);
                self.core.player.set_repeat_one(snap.repeat_one);
                self.core.player.set_normalize(snap.normalize);
                self.core.player.set_default_quality(snap.audio_quality);
            }
            self.core.applied_player_settings_rev.store(rev, Ordering::Release);
        }

        let psnap = self.core.player.snapshot();
        self.core.playback_active.store(psnap.state == audio::PlayState::Playing, Ordering::Release);

        let env_enabled = snap_opt.as_ref().map(|s| s.env_audio).unwrap_or(true) && psnap.state == audio::PlayState::Playing;
        let mut room_for_targets = None;
        if env_enabled && self.core.in_world.load(Ordering::Acquire) {
            if let Some(level) = host.client_session().client_level() {
                if let Some(cam) = host.camera() {
                    let pos_i = [cam.position[0].floor() as i32, cam.position[1].floor() as i32, cam.position[2].floor() as i32];
                    let sky = level.can_see_sky(host, pos_i).unwrap_or(true);
                    let rain = if level.is_raining_at(host, pos_i).unwrap_or(false) { 1.0 } else { 0.0 };
                    self.core.lock_main().env_ctx = audio::env::ListenerEnvironment {
                        underwater: false,
                        sky_visible: sky,
                        enclosure: 0.0,
                        rain,
                    };
                    let mut guard = self.core.lock_main();
                    let tick_now = guard.tick;
                    guard.room_sampler.update(true, cam.position, cam.yaw as f32, tick_now, &|bx, by, bz| {
                        let Some(st) = level.block_state(host, [bx, by, bz]) else { return 0.1 };
                        let bs = host.block_states();
                        let air = bs.is_air(st).unwrap_or(false);
                        let repl = bs.replaceable(st).unwrap_or(false);
                        let non_solid = match bs.collision(st) {
                            Some(mod_api::StateCollision::Fixed(v)) | Some(mod_api::StateCollision::Contextual(v)) => v.is_empty(),
                            _ => true,
                        };
                        if air || repl {
                            return -1.0;
                        }
                        let (step_id, break_id) = bs
                            .sound(st)
                            .map(|bs| (bs.step.to_string(), bs.break_sound.to_string()))
                            .unwrap_or_default();
                        audio::env::absorption_for_block(&step_id, &break_id, non_solid, air)
                    });
                    room_for_targets = guard.room_sampler.room;
                }
            }
        } else if !env_enabled || !self.core.in_world.load(Ordering::Acquire) {
            self.core.lock_main().room_sampler.clear();
        }
        let env_ctx = self.core.lock_main().env_ctx;
        let targets = audio::env::compute_targets(env_enabled, true, 1.0, Some(&env_ctx), room_for_targets.as_ref());
        self.core.player.set_env_targets(targets);
    }

    fn handle_input_key(&self, host: &mut dyn ClientHost, event: &InputKeyEvent<'_>) {
        if !matches!(event.action, KeyAction::Press) {
            return;
        }
        let (bound_key, bound_mods) = self.current_open_binding(host);
        if event.key != bound_key.as_str() {
            return;
        }
        if bound_mods != 0 && (event.modifiers & 0x07) != (bound_mods & 0x07) {
            return;
        }

        if self.is_our_screen(host) {
            host.mod_screen_close(MOD_ID);
        } else if host.current_screen().is_none() {
            // 与上游 `mc.screen == null` 行为一致：只在没有任何界面打开时按热键弹窗，
            // 避免在聊天框里打字输入 'm' 时误打开音乐界面。
            let _ = host.mod_screen_open(MOD_ID);
        }
    }

    fn handle_screen_render(
        &self,
        host: &dyn ClientHost,
        draw: &mut dyn mod_api::DrawContext,
        partial_tick: f32,
        mouse: [f32; 2],
    ) {
        if !self.is_our_screen(host) {
            return;
        }
        let win_size = draw.size();
        let dt_secs = (draw.game_time_delta_ticks() * 0.05).max(0.0);
        let layout = ui::compute_layout(win_size[0], win_size[1]);

        let snapshot = {
            let mut guard = self.core.lock_main();
            guard.ui_layout = layout;
            let targets: Vec<bool> = guard.modules.entries().iter().map(|e| e.enabled).collect();
            guard
                .ui_visual
                .advance(&targets, mouse, &layout, dt_secs);

            let rows: Vec<ui::ModuleRowSnapshot> = guard
                .modules
                .entries()
                .iter()
                .map(|e| ui::ModuleRowSnapshot {
                    name: e.name.to_owned(),
                    enabled: e.enabled,
                })
                .collect();
            let pstats = self.core.pool.stats();
            let nstats = guard.inbound.stats();
            let game_line = format!(
                "游戏版本: {} (协议 {}) · 主线程 Tick: {} · 配置阶段: {:?}",
                host.game_version(),
                host.game_protocol_version(),
                guard.tick,
                guard.config.phase()
            );
            let pool_line = format!(
                "后台线程池: 已提交 {} / 完成 {} / 失败 {} / panic 隔离 {} (工作线程 {})",
                pstats.submitted,
                pstats.completed,
                pstats.failed,
                pstats.panicked,
                pstats.started_workers
            );
            let network_line = format!(
                "原始通道缓存: music={} party={} (满队列丢弃 {} · 超大丢弃 {})",
                nstats.queued_music, nstats.queued_party, nstats.dropped_queue_full, nstats.dropped_too_large
            );
            ui::UiRenderSnapshot {
                game_line,
                config_status: guard.config.status_line().to_owned(),
                error_line: guard.config.last_error().map(str::to_owned),
                pool_line,
                network_line,
                rows,
                toggle_mix: guard.ui_visual.toggle_mix.clone(),
                hover_mix: guard.ui_visual.hover_mix.clone(),
                phase_ticks: guard.tick as f32 + partial_tick.clamp(0.0, 1.0),
            }
        };

        ui::render_screen(draw, &layout, &snapshot);
    }

    fn handle_screen_mouse_pressed(
        &self,
        host: &dyn ClientHost,
        event: &ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if !self.is_our_screen(host) || event.button != 0 {
            return Flow::Continue;
        }
        let hit = {
            let guard = self.core.lock_main();
            ui::hit_test(&guard.ui_layout, event.screen.mouse)
        };
        match hit {
            Some(ui::HitTarget::ToggleModule(idx)) => {
                let mut guard = self.core.lock_main();
                if let Some(name) = guard.modules.name_at(idx) {
                    let MainState { config, modules, tick, .. } = &mut *guard;
                    config.toggle_module(name, modules, *tick);
                }
                Flow::Cancel
            }
            Some(ui::HitTarget::SaveNow) => {
                let mut guard = self.core.lock_main();
                let tick = guard.tick;
                let MainState { config, .. } = &mut *guard;
                config.request_immediate_save(tick, &self.core.pool, &self.core.inbox_tx);
                Flow::Cancel
            }
            Some(ui::HitTarget::Close) => {
                self.core.pending_close.store(true, Ordering::Release);
                Flow::Cancel
            }
            None => Flow::Continue,
        }
    }

    fn handle_screen_key_pressed(
        &self,
        host: &dyn ClientHost,
        event: &ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if !self.is_our_screen(host) || event.repeat {
            return Flow::Continue;
        }
        let (bound_key, _) = self.current_open_binding(host);
        if event.key == bound_key.as_str() {
            self.core.pending_close.store(true, Ordering::Release);
            return Flow::Cancel;
        }
        // Esc 等其他按键交给引擎原生关闭 mod screen（随后 `host.mod_screen()` 变为 None）。
        Flow::Continue
    }
}

fn instance_directory_to_path(dir: &mod_api::InstanceDirectory) -> Option<PathBuf> {
    match dir {
        #[cfg(unix)]
        mod_api::InstanceDirectory::Unix(bytes) => {
            use std::os::unix::ffi::OsStringExt;
            Some(PathBuf::from(std::ffi::OsString::from_vec(bytes.clone())))
        }
        #[cfg(windows)]
        mod_api::InstanceDirectory::Windows(units) => {
            use std::os::windows::ffi::OsStringExt;
            Some(PathBuf::from(std::ffi::OsString::from_wide(units)))
        }
        _ => None,
    }
}

#[mod_api::horizon_mod]
impl Hooks for MineKumusicMod {
    fn register(&self, r: &mut dyn Registrar, cx: &RegistrationContext) {
        r.register_key_mapping(
            KeyRegistration::new(KEY_OPEN_ID, KEY_OPEN_DEFAULT)
                .label("key.minekumusic.open")
                .category("key.minekumusic.category"),
        );
        network::register_payload_channels(r);

        if let Ok(dir) = cx.instance_dir() {
            if let Some(path) = instance_directory_to_path(dir) {
                self.core.ensure_store_from_instance(path);
            }
        }
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPreEvent) {
        self.handle_tick(host);
    }

    fn client_packet(&self, _host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        if let Some(payload) = event.packet.custom_payload.as_ref() {
            if network::InboundBuffer::is_tracked_channel(payload.channel.as_str()) {
                let bytes = payload.data.clone();
                let channel = payload.channel.as_str();
                self.core.lock_main().inbound.push(channel, bytes);
            }
        }
    }

    fn client_level_load(&self, _host: &mut dyn ClientHost, _event: &mut mod_api::ClientLevelLoadEvent<'_>) {
        self.core.in_world.store(true, Ordering::Release);
    }

    fn client_level_unload(&self, _host: &mut dyn ClientHost, _event: &mut mod_api::ClientLevelUnloadEvent<'_>) {
        self.core.in_world.store(false, Ordering::Release);
        let mut guard = self.core.lock_main();
        guard.room_sampler.clear();
        guard.server_music.disconnected(&self.core.player);
        guard.server_connection_present = false;
    }

    fn client_disconnecting(&self, _host: &dyn ClientHost, _event: &mut ClientDisconnectingEvent) {
        let mut guard = self.core.lock_main();
        guard.server_music.disconnected(&self.core.player);
        guard.server_connection_present = false;
    }

    fn client_stopping(&self, _host: &mut dyn ClientHost, _event: &mut ClientStoppingEvent) {
        if !self.core.shutdown_started.swap(true, Ordering::AcqRel) {
            {
                let mut guard = self.core.lock_main();
                guard.server_music.disconnected(&self.core.player);
                self.core.player.stop();
                guard.sources_service.shutdown();
                guard.config.flush_on_exit();
            }
            self.core.player.shutdown();
            self.core.pool.shutdown();
        }
    }

    fn input_key(&self, host: &mut dyn ClientHost, event: &mut InputKeyEvent<'_>) {
        self.handle_input_key(host, event);
    }

    fn music(&self, _host: &dyn ClientHost, event: &mut MusicEvent<'_>) {
        // 音乐播放模块启动后将 playback_active 置 true：按 SDK 文档把 volume 淡出到 0 抑制原版 BGM。
        if self.core.playback_active.load(Ordering::Acquire) {
            event.volume = 0.0;
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        self.handle_screen_render(
            host,
            &mut *event.draw,
            event.screen.partial_tick,
            event.screen.mouse,
        );
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        self.handle_screen_mouse_pressed(host, event)
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        self.handle_screen_key_pressed(host, event)
    }
}
