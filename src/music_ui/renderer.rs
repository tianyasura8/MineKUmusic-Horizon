//! Full-featured Liquid-Glass UI renderer, scannable QR matrix modal, playlist cover grid wall,
//! 10-band interactive EQ faders, speed/pitch tuning, draggable seek/volume bars, kinetic scroll,
//! 16-band real-time spectrum visualizer, HUD widgets, and 3D WorldText lyrics layout.

use crate::music_audio::{AcousticsPreset, EqPreset};
use crate::music_channel::{ConnectionPhase, ServerChannelState};
use crate::music_protocol::MusicSourceKind;
use crate::music_sources::AudioQuality;

use super::config::SettingsCategory;
use super::lyric_anim::{
    compute_animated_world_lyrics, render_bottom_karaoke_lyrics,
    render_now_playing_animated_lyrics, render_side_cockpit_lyrics, render_text_flash,
};
use super::qr::encode_qr;
use super::state::{
    MainTab, ModalState, PersonalView, PlayerPopup, ServerTab, UiAction, UiState,
};

const EQ_BAND_LABELS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

/// Minimal 2D canvas abstraction implemented by Sunrise/Horizon 26.3's `DrawContext`.
pub trait UiCanvas {
    fn size(&self) -> [f32; 2];
    fn fill(&mut self, rect: [f32; 4], argb: u32);
    fn fill_gradient(&mut self, rect: [f32; 4], top: u32, bottom: u32);
    fn text(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool);
    fn text_scaled(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool, scale: f32);
    fn text_width(&self, text: &str) -> f32;
    fn sprite(&mut self, name: &str, src: [f32; 4], dst: [f32; 4], tint: Option<u32>) -> bool;
    fn blur_behind(&mut self);
}

#[derive(Debug, Clone)]
pub enum HitAction {
    SwitchMainTab(MainTab),
    SwitchSource(MusicSourceKind),
    SwitchPersonalView(PersonalView),
    SwitchServerTab(ServerTab),
    SwitchSettingsCategory(SettingsCategory),
    FocusSearch,
    TriggerSearch,
    TogglePopup(PlayerPopup),
    OpenTrackMenu(usize),
    SeekBar { rect: [f32; 4] },
    VolumeBar { rect: [f32; 4] },
    EqBandSlider { band: usize, rect: [f32; 4] },
    AdjustSpeed(f32),
    AdjustPitch(i8),
    ResetTuning,
    Dispatch(UiAction),
    ToggleConfigFlag(&'static str),
    AdjustFontScale(f32),
    CycleCockpitColorMode,
    CloseModal,
}

#[derive(Debug, Clone)]
pub struct HitZone {
    pub rect: [f32; 4],
    pub action: HitAction,
}

impl HitZone {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.rect[0]
            && y >= self.rect[1]
            && x <= self.rect[0] + self.rect[2]
            && y <= self.rect[1] + self.rect[3]
    }
}

/// 3D world-space lyric line descriptor for `WorldDrawContext::text`.
#[derive(Debug, Clone)]
pub struct WorldLyricLayout {
    pub position: [f64; 3],
    pub text: String,
    pub color: u32,
    pub scale: f32,
}

fn format_mmss(ms: u64) -> String {
    let total_s = ms / 1000;
    format!("{:02}:{:02}", total_s / 60, total_s % 60)
}

fn playlist_card_color(id: &str) -> u32 {
    let mut hash: u32 = 2166136261;
    for b in id.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    let palette = [
        0xCC2A_4B7C, 0xCC5B_3266, 0xCC24_6A5B, 0xCC7B_4A2B,
        0xCC3B_427A, 0xCC6D_2F4C, 0xCC1E_5F74, 0xCC4B_5D2A,
    ];
    palette[(hash as usize) % palette.len()]
}

/// Compute world-space 3D lyric lines anchored ahead of the camera.
pub fn compute_world_lyrics(
    ui: &UiState,
    camera_pos: [f64; 3],
    yaw_rad: f64,
) -> Vec<WorldLyricLayout> {
    compute_animated_world_lyrics(ui, camera_pos, yaw_rad)
}

/// Render the full MineKUmusic client screen, update `ui.scroll_max`, and return interactive hitboxes.
pub fn render_screen(
    canvas: &mut dyn UiCanvas,
    ui: &mut UiState,
    server: &ServerChannelState,
    now_ms: u64,
) -> Vec<HitZone> {
    let [w, h] = canvas.size();
    let mut hits = Vec::new();
    let p = ui.palette;
    let fs = ui.config.font_scale;
    let mobile = ui.config.mobile_touch_mode || w < 520.0;
    let btn_h = if mobile {
        ui.config.min_touch_target_dp.max(28.0).min(36.0)
    } else {
        24.0
    };

    // 1. Frosted liquid-glass backdrop
    canvas.blur_behind();
    canvas.fill_gradient([0.0, 0.0, w, h], p.backdrop, 0xE608_0A10);

    let pad = if mobile { 8.0 } else { 14.0 };
    let top_h = btn_h + 12.0;
    let bar_h = if mobile { 66.0 } else { 58.0 };

    // 2. TopBar (Navigation tabs + Desktop source pills + Close)
    canvas.fill([pad, pad, w - pad * 2.0, top_h], p.panel_bg);
    let mut x = pad + 8.0;
    let tab_y = pad + 6.0;
    for (tab, label) in [
        (MainTab::Personal, "个人曲库"),
        (MainTab::Server, "全服点歌"),
        (MainTab::NowPlaying, "正在播放"),
        (MainTab::Settings, "设置"),
    ] {
        let tw = (canvas.text_width(label) * fs + 18.0).max(if mobile { 52.0 } else { 62.0 });
        let active = ui.main_tab == tab;
        canvas.fill(
            [x, tab_y, tw, btn_h],
            if active { p.accent_soft } else { 0x22FF_FFFF },
        );
        canvas.text_scaled(
            label,
            [x + 9.0, tab_y + (btn_h - 9.0 * fs) * 0.5],
            if active { p.accent } else { p.text_primary },
            true,
            fs,
        );
        hits.push(HitZone {
            rect: [x, tab_y, tw, btn_h],
            action: HitAction::SwitchMainTab(tab),
        });
        x += tw + 6.0;
    }

    if !mobile {
        for src in [MusicSourceKind::Netease, MusicSourceKind::Qq, MusicSourceKind::Kugou] {
            let lbl = match src {
                MusicSourceKind::Netease => "网易云",
                MusicSourceKind::Qq => "QQ",
                MusicSourceKind::Kugou => "酷狗",
            };
            let sw = canvas.text_width(lbl) * fs + 14.0;
            let active = ui.active_source == src;
            canvas.fill(
                [x, tab_y, sw, btn_h],
                if active { p.accent } else { 0x18FF_FFFF },
            );
            canvas.text_scaled(
                lbl,
                [x + 7.0, tab_y + (btn_h - 9.0 * fs) * 0.5],
                if active { 0xFF0A_0E16 } else { p.text_secondary },
                false,
                fs,
            );
            hits.push(HitZone {
                rect: [x, tab_y, sw, btn_h],
                action: HitAction::SwitchSource(src),
            });
            x += sw + 4.0;
        }
    }

    let close_w = btn_h;
    let close_x = w - pad - close_w - 6.0;
    canvas.fill([close_x, tab_y, close_w, btn_h], 0x33EF_5350);
    canvas.text_scaled(
        "×",
        [close_x + close_w * 0.35, tab_y + (btn_h - 9.0 * fs) * 0.5],
        p.text_primary,
        true,
        fs,
    );
    hits.push(HitZone {
        rect: [close_x, tab_y, close_w, btn_h],
        action: HitAction::Dispatch(UiAction::CloseScreen),
    });

    // 3. Main Content Area
    let content_y = pad + top_h + 8.0;
    let content_h = (h - content_y - bar_h - pad * 2.0).max(80.0);
    let content_rect = [pad, content_y, w - pad * 2.0, content_h];
    canvas.fill(content_rect, p.panel_bg);

    ui.scroll_max = match ui.main_tab {
        MainTab::Personal => render_personal_tab(canvas, ui, content_rect, mobile, btn_h, &mut hits),
        MainTab::Server => render_server_tab(canvas, ui, server, content_rect, mobile, btn_h, &mut hits),
        MainTab::NowPlaying => {
            render_now_playing_tab(canvas, ui, content_rect);
            0.0
        }
        MainTab::Settings => render_settings_tab(canvas, ui, content_rect, mobile, btn_h, &mut hits),
    };
    ui.scroll_offset = ui.scroll_offset.clamp(0.0, ui.scroll_max);

    // 4. Floating Liquid-Glass PlayerBar
    let bar_y = h - bar_h - pad;
    let bar_rect = [pad, bar_y, w - pad * 2.0, bar_h];
    canvas.fill(bar_rect, p.glass_bar);
    render_player_bar(canvas, ui, server, bar_rect, mobile, &mut hits);

    // 5. Active Popup (Quality / 10-band EQ / Tune / Queue)
    if ui.popup != PlayerPopup::None {
        let (pw, ph) = match ui.popup {
            PlayerPopup::Eq => ((w - pad * 2.0).min(340.0), (h - bar_h - pad * 3.0).min(242.0)),
            PlayerPopup::Tune => ((w - pad * 2.0).min(290.0), 218.0),
            PlayerPopup::Queue => ((w - pad * 2.0).min(300.0), 220.0),
            _ => (230.0, 152.0),
        };
        let px = (w - pad - pw).max(pad);
        let py = (bar_y - ph - 6.0).max(pad);
        render_popup(canvas, ui, [px, py, pw, ph], &mut hits);
    }

    // 6. Active Modal (Fee Confirmation / Personal Play Confirm / QR Matrix Login / Track Sheet)
    if !matches!(ui.modal, ModalState::None) || server.active_quote.is_some() {
        render_modal(canvas, ui, server, [w, h], now_ms, btn_h, &mut hits);
    }

    // 7. Toast notification
    if let Some(toast) = &ui.toast {
        let tw = (canvas.text_width(&toast.text) * fs + 24.0).min(w - 40.0);
        let tx = (w - tw) * 0.5;
        let ty = content_y + 8.0;
        canvas.fill(
            [tx, ty, tw, 24.0],
            if toast.is_error { 0xE6B7_1C1C } else { 0xE61B_5E20 },
        );
        canvas.text_scaled(&toast.text, [tx + 12.0, ty + 7.0], p.text_primary, true, fs);
    }

    hits
}

fn render_personal_tab(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    rect: [f32; 4],
    mobile: bool,
    btn_h: f32,
    hits: &mut Vec<HitZone>,
) -> f32 {
    let [rx, ry, rw, rh] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;

    // Search bar row
    let search_w = (rw - 92.0).max(120.0);
    canvas.fill(
        [rx + 10.0, ry + 8.0, search_w, btn_h],
        if ui.search_focused { p.panel_elevated } else { 0x2600_0000 },
    );
    let placeholder = if ui.search_input.is_empty() {
        "点击搜索歌曲、歌手或专辑..."
    } else {
        ui.search_input.as_str()
    };
    canvas.text_scaled(
        placeholder,
        [rx + 18.0, ry + 8.0 + (btn_h - 9.0 * fs) * 0.5],
        if ui.search_input.is_empty() { p.text_muted } else { p.text_primary },
        false,
        fs,
    );
    hits.push(HitZone {
        rect: [rx + 10.0, ry + 8.0, search_w, btn_h],
        action: HitAction::FocusSearch,
    });

    let go_x = rx + 16.0 + search_w;
    canvas.fill([go_x, ry + 8.0, 66.0, btn_h], p.accent);
    canvas.text_scaled(
        "搜索",
        [go_x + 20.0, ry + 8.0 + (btn_h - 9.0 * fs) * 0.5],
        0xFF0A_0E16,
        false,
        fs,
    );
    hits.push(HitZone {
        rect: [go_x, ry + 8.0, 66.0, btn_h],
        action: HitAction::TriggerSearch,
    });

    let mut nav_y = ry + btn_h + 14.0;

    // Mobile source selector pills
    if mobile {
        let mut sx = rx + 10.0;
        for src in [MusicSourceKind::Netease, MusicSourceKind::Qq, MusicSourceKind::Kugou] {
            let lbl = match src {
                MusicSourceKind::Netease => "网易云",
                MusicSourceKind::Qq => "QQ音乐",
                MusicSourceKind::Kugou => "酷狗",
            };
            let sw = canvas.text_width(lbl) * fs + 16.0;
            let active = ui.active_source == src;
            canvas.fill([sx, nav_y, sw, 22.0], if active { p.accent } else { 0x1AFF_FFFF });
            canvas.text_scaled(
                lbl,
                [sx + 8.0, nav_y + 6.0],
                if active { 0xFF0A_0E16 } else { p.text_secondary },
                false,
                fs * 0.9,
            );
            hits.push(HitZone {
                rect: [sx, nav_y, sw, 22.0],
                action: HitAction::SwitchSource(src),
            });
            sx += sw + 6.0;
        }
        nav_y += 28.0;
    }

    // Sub-navigation pills
    let mut nx = rx + 10.0;
    for (view, lbl) in [
        (PersonalView::Home, "推荐主页"),
        (PersonalView::DailyRecommend, "每日推荐"),
        (PersonalView::PersonalFm, "私人FM"),
        (PersonalView::Playlists, "我的歌单"),
        (PersonalView::CloudDisk, "音乐云盘"),
    ] {
        let bw = canvas.text_width(lbl) * fs + 14.0;
        if nx + bw > rx + rw - 10.0 {
            break;
        }
        let active = ui.personal_view == view;
        canvas.fill([nx, nav_y, bw, 22.0], if active { p.accent_soft } else { 0x18FF_FFFF });
        canvas.text_scaled(
            lbl,
            [nx + 7.0, nav_y + 6.0],
            if active { p.accent } else { p.text_secondary },
            false,
            fs,
        );
        hits.push(HitZone {
            rect: [nx, nav_y, bw, 22.0],
            action: HitAction::SwitchPersonalView(view),
        });
        nx += bw + 6.0;
    }

    let list_y = nav_y + 30.0;
    let viewport_h = (ry + rh - list_y - 6.0).max(40.0);

    // Playlist Cover Grid Wall when viewing `My Playlists`
    if ui.personal_view == PersonalView::Playlists {
        if ui.personal_playlists.is_empty() {
            canvas.text_scaled(
                "尚未加载个人歌单，请先扫码登录当前音源",
                [rx + 16.0, list_y + 18.0],
                p.text_muted,
                false,
                fs,
            );
            let qr_rect = [rx + 16.0, list_y + 44.0, 128.0, btn_h];
            canvas.fill(qr_rect, p.accent_soft);
            canvas.text_scaled(
                "扫码登录当前音源",
                [qr_rect[0] + 12.0, qr_rect[1] + (btn_h - 9.0 * fs) * 0.5],
                p.accent,
                false,
                fs,
            );
            hits.push(HitZone {
                rect: qr_rect,
                action: HitAction::Dispatch(UiAction::StartPersonalQrLogin(ui.active_source)),
            });
            return 0.0;
        }
        let cols: usize = if mobile { 2 } else if rw > 620.0 { 4 } else { 3 };
        let gap = 10.0;
        let card_w = ((rw - 20.0) - gap * ((cols - 1) as f32)) / (cols as f32);
        let card_h = if mobile { 78.0 } else { 88.0 };
        let total_rows = ui.personal_playlists.len().div_ceil(cols);
        let total_h = (total_rows as f32) * (card_h + gap);

        for (idx, pl) in ui.personal_playlists.iter().enumerate() {
            let row = idx / cols;
            let col = idx % cols;
            let cx = rx + 10.0 + (col as f32) * (card_w + gap);
            let cy = list_y + (row as f32) * (card_h + gap) - ui.scroll_offset;
            if cy + card_h < list_y || cy > ry + rh - 4.0 {
                continue;
            }
            let bg = playlist_card_color(&pl.id);
            canvas.fill([cx, cy, card_w, card_h], 0x22FF_FFFF);
            let art_sz = card_h - 14.0;
            canvas.fill([cx + 7.0, cy + 7.0, art_sz, art_sz], bg);
            canvas.text_scaled(
                "♫",
                [cx + 7.0 + art_sz * 0.34, cy + 7.0 + art_sz * 0.34],
                p.text_primary,
                true,
                fs * 1.2,
            );
            let text_x = cx + art_sz + 14.0;
            canvas.text_scaled(&pl.name, [text_x, cy + 14.0], p.text_primary, true, fs * 0.92);
            canvas.text_scaled(
                &format!("{} 首曲目", pl.track_count),
                [text_x, cy + 34.0],
                p.text_secondary,
                false,
                fs * 0.82,
            );
            hits.push(HitZone {
                rect: [cx, cy, card_w, card_h],
                action: HitAction::Dispatch(UiAction::OpenPersonalPlaylist {
                    id: pl.id.clone(),
                    name: pl.name.clone(),
                }),
            });
        }
        return (total_h - viewport_h).max(0.0);
    }

    // Active playlist breadcrumb banner
    let mut track_list_y = list_y;
    if ui.personal_view == PersonalView::PlaylistTracks && !ui.active_playlist_name.is_empty() {
        canvas.text_scaled(
            &format!("歌单：{}（点击曲目播放）", ui.active_playlist_name),
            [rx + 14.0, track_list_y + 2.0],
            p.accent,
            false,
            fs * 0.9,
        );
        track_list_y += 20.0;
    }

    let row_h = if mobile { 38.0 } else { 30.0 };
    if ui.personal_tracks.is_empty() {
        canvas.text_scaled(
            "暂无歌曲，输入关键词搜索或扫码登录加载个人歌单",
            [rx + 16.0, track_list_y + 20.0],
            p.text_muted,
            false,
            fs,
        );
        let qr_rect = [rx + 16.0, track_list_y + 46.0, 128.0, btn_h];
        canvas.fill(qr_rect, p.accent_soft);
        canvas.text_scaled(
            "扫码登录当前音源",
            [qr_rect[0] + 12.0, qr_rect[1] + (btn_h - 9.0 * fs) * 0.5],
            p.accent,
            false,
            fs,
        );
        hits.push(HitZone {
            rect: qr_rect,
            action: HitAction::Dispatch(UiAction::StartPersonalQrLogin(ui.active_source)),
        });
        return 0.0;
    }

    let total_h = (ui.personal_tracks.len() as f32) * row_h;
    for (i, track) in ui.personal_tracks.iter().enumerate() {
        let y = track_list_y + (i as f32) * row_h - ui.scroll_offset;
        if y + row_h < track_list_y || y > ry + rh - 4.0 {
            continue;
        }
        canvas.fill(
            [rx + 10.0, y, rw - 20.0, row_h - 3.0],
            if i % 2 == 0 { 0x16FF_FFFF } else { 0x0CFF_FFFF },
        );
        let line = format!("{} - {}", track.title, track.artist);
        canvas.text_scaled(&line, [rx + 18.0, y + 7.0], p.text_primary, false, fs);
        if track.vip {
            canvas.text_scaled("VIP", [rx + rw - 78.0, y + 7.0], p.vip_gold, false, fs * 0.85);
        }
        hits.push(HitZone {
            rect: [rx + 10.0, y, rw - 54.0, row_h - 3.0],
            action: HitAction::Dispatch(UiAction::PlayPersonalTrack(track.clone())),
        });
        let menu_rect = [rx + rw - 42.0, y, 32.0, row_h - 3.0];
        canvas.fill(menu_rect, 0x22FF_FFFF);
        canvas.text_scaled("⋮", [menu_rect[0] + 13.0, y + 7.0], p.text_secondary, false, fs);
        hits.push(HitZone {
            rect: menu_rect,
            action: HitAction::OpenTrackMenu(i),
        });
    }
    (total_h - (ry + rh - track_list_y - 6.0)).max(0.0)
}

fn render_server_tab(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    server: &ServerChannelState,
    rect: [f32; 4],
    mobile: bool,
    btn_h: f32,
    hits: &mut Vec<HitZone>,
) -> f32 {
    let [rx, ry, rw, rh] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;

    if server.phase == ConnectionPhase::Offline {
        canvas.text_scaled(
            "当前未连接支持 MineKUmusic 全服点歌的服务器",
            [rx + 20.0, ry + 24.0],
            p.text_secondary,
            true,
            fs,
        );
        canvas.text_scaled(
            "进入多人服务器后会自动通过 dangomusic:channel 完成握手",
            [rx + 20.0, ry + 44.0],
            p.text_muted,
            false,
            fs,
        );
        return 0.0;
    }

    let left_w = if mobile { rw - 20.0 } else { (rw * 0.36).clamp(160.0, 260.0) };
    let left_h = if mobile { 112.0 } else { rh - 16.0 };
    canvas.fill([rx + 10.0, ry + 8.0, left_w, left_h], p.panel_elevated);

    let status_lbl = if server.joined {
        format!("已加入频道 · {} 人在听 · {}ms", server.snapshot.listener_count, server.one_way_ms)
    } else {
        format!("未加入频道 · {} 人在线", server.snapshot.listener_count)
    };
    canvas.text_scaled(&status_lbl, [rx + 18.0, ry + 16.0], p.accent, false, fs * 0.9);

    if let Some(np) = &server.snapshot.now_playing {
        canvas.text_scaled(&np.track.title, [rx + 18.0, ry + 36.0], p.text_primary, true, fs);
        let sub = format!("{} · 点歌人: {}", np.track.artist, np.requester_name);
        canvas.text_scaled(&sub, [rx + 18.0, ry + 52.0], p.text_secondary, false, fs * 0.88);
    } else {
        canvas.fill([rx + 24.0, ry + 36.0, 36.0, 36.0], 0xFF5D_4037);
        canvas.fill([rx + 32.0, ry + 44.0, 20.0, 4.0], 0xFF1A_1A1A);
        canvas.text_scaled("全服点歌空闲中", [rx + 68.0, ry + 42.0], p.text_primary, false, fs);
        canvas.text_scaled("搜索歌曲即可点播", [rx + 68.0, ry + 58.0], p.text_muted, false, fs * 0.85);
    }

    let join_rect = [rx + 18.0, ry + left_h - btn_h, 88.0, btn_h];
    canvas.fill(join_rect, if server.joined { p.danger } else { p.success });
    canvas.text_scaled(
        if server.joined { "退出频道" } else { "加入频道" },
        [join_rect[0] + 16.0, join_rect[1] + (btn_h - 9.0 * fs) * 0.5],
        p.text_primary,
        false,
        fs,
    );
    hits.push(HitZone {
        rect: join_rect,
        action: HitAction::Dispatch(if server.joined {
            UiAction::LeaveServerChannel
        } else {
            UiAction::JoinServerChannel
        }),
    });

    if server.joined {
        let vote_rect = [rx + 112.0, ry + left_h - btn_h, 92.0, btn_h];
        let v_lbl = format!(
            "投票切歌 {}/{}",
            server.snapshot.vote_skip.votes,
            server.snapshot.vote_skip.required.max(1)
        );
        canvas.fill(vote_rect, p.accent_soft);
        canvas.text_scaled(
            &v_lbl,
            [vote_rect[0] + 8.0, vote_rect[1] + (btn_h - 9.0 * fs) * 0.5],
            p.accent,
            false,
            fs * 0.88,
        );
        hits.push(HitZone {
            rect: vote_rect,
            action: HitAction::Dispatch(UiAction::VoteSkipServer),
        });
    }

    let right_x = if mobile { rx + 10.0 } else { rx + left_w + 18.0 };
    let right_y = if mobile { ry + left_h + 14.0 } else { ry + 8.0 };
    let right_w = if mobile { rw - 20.0 } else { rw - left_w - 28.0 };
    let right_h = if mobile { (rh - left_h - 22.0).max(60.0) } else { rh - 16.0 };
    canvas.fill([right_x, right_y, right_w, right_h], 0x2000_0000);

    let mut tx = right_x + 8.0;
    for (tab, lbl) in [
        (ServerTab::Queue, "点歌队列"),
        (ServerTab::Search, "全服搜歌"),
        (ServerTab::History, "播放历史"),
        (ServerTab::Accounts, "共享账号"),
    ] {
        let tw = canvas.text_width(lbl) * fs + 14.0;
        let active = ui.server_tab == tab;
        canvas.fill([tx, right_y + 6.0, tw, 22.0], if active { p.accent_soft } else { 0x16FF_FFFF });
        canvas.text_scaled(
            lbl,
            [tx + 7.0, right_y + 12.0],
            if active { p.accent } else { p.text_secondary },
            false,
            fs,
        );
        hits.push(HitZone {
            rect: [tx, right_y + 6.0, tw, 22.0],
            action: HitAction::SwitchServerTab(tab),
        });
        tx += tw + 6.0;
    }

    let mut body_y = right_y + 34.0;
    let row_h = if mobile { 36.0 } else { 28.0 };
    let bottom_y = right_y + right_h - 4.0;

    match ui.server_tab {
        ServerTab::Queue => {
            let total_h = (server.queue_items.len() as f32) * row_h;
            for (i, entry) in server.queue_items.iter().enumerate() {
                let y = body_y + (i as f32) * row_h - ui.scroll_offset;
                if y + row_h < body_y || y > bottom_y {
                    continue;
                }
                let wait_s = entry.estimated_wait_ms / 1000;
                let line = format!(
                    "#{:02} {} - {} ({}) 预计{}m{:02}s",
                    i + 1,
                    entry.track.title,
                    entry.track.artist,
                    entry.requester_name,
                    wait_s / 60,
                    wait_s % 60
                );
                canvas.text_scaled(&line, [right_x + 10.0, y + 6.0], p.text_primary, false, fs * 0.92);
                if entry.can_withdraw {
                    let wd = [right_x + right_w - 54.0, y + 2.0, 46.0, row_h - 6.0];
                    canvas.fill(wd, 0x44EF_5350);
                    canvas.text_scaled("撤回", [wd[0] + 10.0, y + 6.0], p.danger, false, fs * 0.85);
                    hits.push(HitZone {
                        rect: wd,
                        action: HitAction::Dispatch(UiAction::WithdrawServerEntry(entry.entry_id.clone())),
                    });
                }
            }
            (total_h - (bottom_y - body_y)).max(0.0)
        }
        ServerTab::Search => {
            // Dedicated Server Search bar + NetEase/QQ source switch
            let s_bar_w = (right_w - 150.0).max(90.0);
            canvas.fill(
                [right_x + 8.0, body_y, s_bar_w, btn_h],
                if ui.search_focused { p.panel_elevated } else { 0x2600_0000 },
            );
            let txt = if ui.search_input.is_empty() {
                "输入歌名搜全服点歌..."
            } else {
                ui.search_input.as_str()
            };
            canvas.text_scaled(
                txt,
                [right_x + 14.0, body_y + (btn_h - 9.0 * fs) * 0.5],
                if ui.search_input.is_empty() { p.text_muted } else { p.text_primary },
                false,
                fs * 0.9,
            );
            hits.push(HitZone {
                rect: [right_x + 8.0, body_y, s_bar_w, btn_h],
                action: HitAction::FocusSearch,
            });

            // Toggle NetEase / QQ for server search
            let src_x = right_x + 12.0 + s_bar_w;
            let next_src = if ui.active_source == MusicSourceKind::Qq {
                MusicSourceKind::Netease
            } else {
                MusicSourceKind::Qq
            };
            let src_lbl = if ui.active_source == MusicSourceKind::Qq { "QQ" } else { "网易" };
            canvas.fill([src_x, body_y, 44.0, btn_h], p.accent_soft);
            canvas.text_scaled(
                src_lbl,
                [src_x + 10.0, body_y + (btn_h - 9.0 * fs) * 0.5],
                p.accent,
                false,
                fs * 0.88,
            );
            hits.push(HitZone {
                rect: [src_x, body_y, 44.0, btn_h],
                action: HitAction::SwitchSource(next_src),
            });

            let go_x = src_x + 48.0;
            canvas.fill([go_x, body_y, 76.0, btn_h], p.accent);
            canvas.text_scaled(
                "搜索点歌",
                [go_x + 12.0, body_y + (btn_h - 9.0 * fs) * 0.5],
                0xFF0A_0E16,
                false,
                fs * 0.88,
            );
            hits.push(HitZone {
                rect: [go_x, body_y, 76.0, btn_h],
                action: HitAction::TriggerSearch,
            });

            body_y += btn_h + 8.0;
            let total_h = (server.search_results.len() as f32) * row_h;
            for (i, item) in server.search_results.iter().enumerate() {
                let y = body_y + (i as f32) * row_h - ui.scroll_offset;
                if y + row_h < body_y || y > bottom_y {
                    continue;
                }
                let line = format!("{} - {}", item.title, item.artist);
                canvas.text_scaled(&line, [right_x + 10.0, y + 6.0], p.text_primary, false, fs * 0.92);
                let req_btn = [right_x + right_w - 54.0, y + 2.0, 46.0, row_h - 6.0];
                canvas.fill(req_btn, p.accent);
                canvas.text_scaled("点歌", [req_btn[0] + 10.0, y + 6.0], 0xFF0A_0E16, false, fs * 0.85);
                hits.push(HitZone {
                    rect: req_btn,
                    action: HitAction::Dispatch(UiAction::RequestServerSong(item.song.clone())),
                });
            }
            (total_h - (bottom_y - body_y)).max(0.0)
        }
        ServerTab::History => {
            let total_h = (server.history_items.len() as f32) * row_h;
            for (i, h_item) in server.history_items.iter().enumerate() {
                let y = body_y + (i as f32) * row_h - ui.scroll_offset;
                if y + row_h < body_y || y > bottom_y {
                    continue;
                }
                let tag = if h_item.skipped { "[已跳过] " } else { "" };
                let line = format!(
                    "{}{} - {} ({})",
                    tag, h_item.track.title, h_item.track.artist, h_item.requester_name
                );
                canvas.text_scaled(&line, [right_x + 10.0, y + 6.0], p.text_secondary, false, fs * 0.9);
            }
            (total_h - (bottom_y - body_y)).max(0.0)
        }
        ServerTab::Accounts => {
            // Action row to share/withdraw VIP accounts via QR login
            let mut ax = right_x + 8.0;
            for (lbl, act, col) in [
                ("扫码共享网易云", UiAction::StartServerQrLogin(MusicSourceKind::Netease), p.accent_soft),
                ("扫码共享QQ", UiAction::StartServerQrLogin(MusicSourceKind::Qq), p.accent_soft),
                ("撤回共享", UiAction::WithdrawServerAccount(ui.active_source), 0x33EF_5350),
            ] {
                let aw = canvas.text_width(lbl) * fs * 0.88 + 14.0;
                if ax + aw > right_x + right_w - 6.0 {
                    break;
                }
                canvas.fill([ax, body_y, aw, 22.0], col);
                canvas.text_scaled(lbl, [ax + 7.0, body_y + 6.0], p.text_primary, false, fs * 0.85);
                hits.push(HitZone {
                    rect: [ax, body_y, aw, 22.0],
                    action: HitAction::Dispatch(act),
                });
                ax += aw + 6.0;
            }
            body_y += 28.0;
            let total_h = (server.accounts.len() as f32) * row_h;
            for (i, acc) in server.accounts.iter().enumerate() {
                let y = body_y + (i as f32) * row_h - ui.scroll_offset;
                if y + row_h < body_y || y > bottom_y {
                    continue;
                }
                let line = format!(
                    "[{}] {} · 贡献者: {} {}",
                    acc.source,
                    acc.nickname,
                    acc.contributor,
                    if acc.is_vip { "(VIP)" } else { "" }
                );
                canvas.text_scaled(&line, [right_x + 10.0, y + 6.0], p.text_primary, false, fs * 0.9);
            }
            (total_h - (bottom_y - body_y)).max(0.0)
        }
    }
}

fn render_now_playing_tab(canvas: &mut dyn UiCanvas, ui: &UiState, rect: [f32; 4]) {
    let [rx, ry, rw, rh] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;

    // Cover square on top-left
    let cov = 54.0;
    let cov_rect = [rx + 20.0, ry + 14.0, cov, cov];
    let drew_cover = ui
        .current_track_cover_sprite
        .as_deref()
        .is_some_and(|s| canvas.sprite(s, [0.0, 0.0, 1.0, 1.0], cov_rect, None));
    if !drew_cover {
        canvas.fill(cov_rect, p.accent_soft);
        canvas.text_scaled("♪", [cov_rect[0] + 19.0, cov_rect[1] + 18.0], p.accent, true, fs * 1.4);
    }

    let title = if ui.current_track_title.is_empty() {
        "未在播放歌曲"
    } else {
        ui.current_track_title.as_str()
    };
    canvas.text_scaled(title, [rx + 84.0, ry + 20.0], p.text_primary, true, fs * 1.15);
    canvas.text_scaled(
        &format!("{} · {}", ui.current_track_artist, ui.current_track_album),
        [rx + 84.0, ry + 40.0],
        p.text_secondary,
        false,
        fs * 0.92,
    );

    // 16-band Real-Time Spectrum Visualizer along the bottom of the Now Playing panel
    let spec_h = 34.0;
    let spec_y = ry + rh - spec_h - 8.0;
    let spec_w = (rw - 48.0).min(340.0);
    let spec_x = rx + (rw - spec_w) * 0.5;
    let bar_gap = 3.0;
    let bar_w = ((spec_w - bar_gap * 15.0) / 16.0).max(4.0);
    for (i, &energy) in ui.spectrum_bars.iter().enumerate() {
        let bh = (energy * spec_h).max(2.0);
        let bx = spec_x + (i as f32) * (bar_w + bar_gap);
        canvas.fill_gradient(
            [bx, spec_y + (spec_h - bh), bar_w, bh],
            p.accent,
            p.accent_soft,
        );
    }

    // Spring-scrolled Word-by-Word Animated Karaoke Lyrics
    let lyric_h = (spec_y - (ry + 74.0) - 6.0).max(40.0);
    render_now_playing_animated_lyrics(canvas, ui, [rx + 16.0, ry + 74.0, rw - 32.0, lyric_h]);
}

fn render_settings_tab(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    rect: [f32; 4],
    mobile: bool,
    btn_h: f32,
    hits: &mut Vec<HitZone>,
) -> f32 {
    let [rx, ry, rw, rh] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;

    let mut cx = rx + 10.0;
    for cat in SettingsCategory::all() {
        let lbl = cat.label();
        let cw = canvas.text_width(lbl) * fs + 14.0;
        let active = ui.settings_category == *cat;
        canvas.fill([cx, ry + 8.0, cw, 22.0], if active { p.accent_soft } else { 0x16FF_FFFF });
        canvas.text_scaled(
            lbl,
            [cx + 7.0, ry + 14.0],
            if active { p.accent } else { p.text_secondary },
            false,
            fs,
        );
        hits.push(HitZone {
            rect: [cx, ry + 8.0, cw, 22.0],
            action: HitAction::SwitchSettingsCategory(*cat),
        });
        cx += cw + 6.0;
    }

    let toggles: &[(&str, &'static str, bool)] = match ui.settings_category {
        SettingsCategory::General => &[
            ("封面动态主题色", "dynamic_cover_accent", ui.config.dynamic_cover_accent),
            ("自动压制原版 Minecraft BGM", "suppress_vanilla_bgm", ui.config.suppress_vanilla_bgm),
        ],
        SettingsCategory::Audio => &[
            ("响度均衡归一化 (-14 LUFS)", "loudness_normalization", ui.config.loudness_normalization),
        ],
        SettingsCategory::Hud => &[
            ("左上角歌曲卡片 (Song Card)", "song_card", ui.config.hud.song_card_enabled),
            ("顶部灵动岛 (Dynamic Island)", "dynamic_island", ui.config.hud.dynamic_island_enabled),
            ("主菜单正在播放组件", "main_menu_widget", ui.config.hud.main_menu_widget_enabled),
        ],
        SettingsCategory::Lyrics => &[
            ("侧边驾驶舱弹簧歌词 (Side Cockpit)", "side_cockpit", ui.config.hud.side_cockpit_enabled),
            ("侧边歌词靠右停靠（关闭则靠左）", "side_cockpit_right", ui.config.hud.side_cockpit_right),
            ("文闪动效 (TextFlash 逐词砸屏+鼓点)", "text_flash", ui.config.hud.text_flash_enabled),
            ("底部卡拉OK逐字歌词", "cockpit_lyrics", ui.config.hud.cockpit_lyrics_enabled),
            ("逐字弹出动效 (Word Pop)", "word_pop", ui.config.hud.word_pop_enabled),
            ("深层发光光晕 (Deep Glow)", "lyric_glow", ui.config.hud.lyric_glow_enabled),
            ("手绘抖动 (Wiggle 8fps)", "lyric_wiggle", ui.config.hud.lyric_wiggle_enabled),
            ("世界内 3D 歌词 (WorldText)", "world_3d_lyrics", ui.config.hud.world_3d_lyrics_enabled),
            ("显示歌词中文翻译", "lyric_translation", ui.config.hud.show_lyric_translation),
        ],
        SettingsCategory::Mobile => &[
            ("启用移动端大触控布局 (>=40dp)", "mobile_touch_mode", ui.config.mobile_touch_mode),
        ],
        SettingsCategory::Server => &[
            ("进入服务器自动加入全服音乐频道", "auto_join_server", ui.config.auto_join_server_channel),
        ],
    };

    let list_y = ry + 42.0;
    let row_h = if mobile { btn_h + 6.0 } else { 30.0 };
    let mut y = list_y - ui.scroll_offset;
    for (label, flag, enabled) in toggles {
        if y + row_h >= list_y && y <= ry + rh - 6.0 {
            canvas.fill([rx + 12.0, y, rw - 24.0, row_h - 4.0], 0x18FF_FFFF);
            canvas.text_scaled(label, [rx + 22.0, y + 8.0], p.text_primary, false, fs);
            let sw_rect = [rx + rw - 76.0, y + 4.0, 54.0, row_h - 12.0];
            canvas.fill(sw_rect, if *enabled { p.success } else { 0x44FF_FFFF });
            canvas.text_scaled(
                if *enabled { "开启" } else { "关闭" },
                [sw_rect[0] + 12.0, sw_rect[1] + 4.0],
                p.text_primary,
                false,
                fs * 0.9,
            );
            hits.push(HitZone {
                rect: sw_rect,
                action: HitAction::ToggleConfigFlag(flag),
            });
        }
        y += row_h;
    }

    if ui.settings_category == SettingsCategory::Lyrics && y >= list_y - row_h && y <= ry + rh - 6.0 {
        canvas.fill([rx + 12.0, y, rw - 24.0, row_h - 4.0], 0x18FF_FFFF);
        canvas.text_scaled(
            &format!("驾驶舱配色模式: {}", ui.config.hud.cockpit_color_mode.label()),
            [rx + 22.0, y + 8.0],
            p.text_primary,
            false,
            fs,
        );
        let mode_r = [rx + rw - 92.0, y + 4.0, 70.0, row_h - 12.0];
        canvas.fill(mode_r, p.accent_soft);
        canvas.text_scaled("切换配色", [mode_r[0] + 10.0, mode_r[1] + 4.0], p.accent, false, fs * 0.88);
        hits.push(HitZone { rect: mode_r, action: HitAction::CycleCockpitColorMode });
        y += row_h;
    }

    if ui.settings_category == SettingsCategory::General && y <= ry + rh - 6.0 {
        canvas.text_scaled(
            &format!("界面字体缩放: {}%", (ui.config.font_scale * 100.0).round() as i32),
            [rx + 22.0, y + 8.0],
            p.text_primary,
            false,
            fs,
        );
        let minus = [rx + rw - 110.0, y + 4.0, 36.0, 22.0];
        let plus = [rx + rw - 66.0, y + 4.0, 36.0, 22.0];
        canvas.fill(minus, 0x26FF_FFFF);
        canvas.text_scaled("-", [minus[0] + 15.0, minus[1] + 6.0], p.text_primary, false, fs);
        canvas.fill(plus, 0x26FF_FFFF);
        canvas.text_scaled("+", [plus[0] + 15.0, plus[1] + 6.0], p.text_primary, false, fs);
        hits.push(HitZone { rect: minus, action: HitAction::AdjustFontScale(-0.05) });
        hits.push(HitZone { rect: plus, action: HitAction::AdjustFontScale(0.05) });
        y += row_h;
    }
    let total_h = (y + ui.scroll_offset) - list_y;
    (total_h - (ry + rh - list_y - 6.0)).max(0.0)
}

fn render_player_bar(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    server: &ServerChannelState,
    rect: [f32; 4],
    mobile: bool,
    hits: &mut Vec<HitZone>,
) {
    let [bx, by, bw, bh] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;

    // Interactive SeekBar along top edge (expanded 10px touch/drag hit zone)
    let progress = if ui.duration_ms > 0 {
        (ui.position_ms as f32 / ui.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    canvas.fill([bx, by, bw, 4.0], 0x33FF_FFFF);
    canvas.fill([bx, by, bw * progress, 4.0], p.accent);
    let knob_x = (bx + bw * progress - 4.0).clamp(bx, bx + bw - 8.0);
    canvas.fill([knob_x, by - 2.0, 8.0, 8.0], p.text_primary);
    hits.push(HitZone {
        rect: [bx, by - 3.0, bw, 12.0],
        action: HitAction::SeekBar { rect: [bx, by, bw, 4.0] },
    });

    // Cover art square
    let cov = bh - 16.0;
    let cov_rect = [bx + 8.0, by + 10.0, cov, cov];
    let drew_cover = ui
        .current_track_cover_sprite
        .as_deref()
        .is_some_and(|s| canvas.sprite(s, [0.0, 0.0, 1.0, 1.0], cov_rect, None));
    if !drew_cover {
        canvas.fill(cov_rect, p.accent_soft);
        canvas.text_scaled("♪", [cov_rect[0] + cov * 0.35, cov_rect[1] + cov * 0.32], p.accent, true, fs * 1.2);
    }

    // Track info + mm:ss timestamp
    let title = if ui.current_track_title.is_empty() {
        "MineKUmusic"
    } else {
        ui.current_track_title.as_str()
    };
    canvas.text_scaled(title, [bx + cov + 16.0, by + 12.0], p.text_primary, true, fs);
    let time_str = format!("{} / {}", format_mmss(ui.position_ms), format_mmss(ui.duration_ms));
    let sub = if server.joined {
        format!("全服 · {} · {}", ui.current_track_artist, time_str)
    } else {
        format!("{} · {}", ui.current_track_artist, time_str)
    };
    canvas.text_scaled(&sub, [bx + cov + 16.0, by + 29.0], p.text_secondary, false, fs * 0.82);

    // Transport controls (Mode / Prev / Play-Pause / Next)
    let btn_sz = if mobile { 30.0 } else { 26.0 };
    let mid_x = bx + bw * 0.5 - btn_sz * 1.9;
    let mid_y = by + (bh - btn_sz) * 0.5 + 2.0;
    for (i, (sym, act)) in [
        ("⏮", UiAction::PrevTrack),
        (if ui.is_playing { "⏸" } else { "▶" }, UiAction::TogglePlayPause),
        ("⏭", UiAction::NextTrack),
    ]
    .into_iter()
    .enumerate()
    {
        let r = [mid_x + (i as f32) * (btn_sz + 6.0), mid_y, btn_sz, btn_sz];
        canvas.fill(r, if i == 1 { p.accent } else { 0x24FF_FFFF });
        canvas.text_scaled(
            sym,
            [r[0] + btn_sz * 0.3, r[1] + btn_sz * 0.28],
            if i == 1 { 0xFF0A_0E16 } else { p.text_primary },
            false,
            fs,
        );
        hits.push(HitZone {
            rect: r,
            action: HitAction::Dispatch(act),
        });
    }

    // Right popup triggers: Queue / Tune / EQ / Quality + Volume slider on desktop
    let mut rx = bx + bw - 8.0;
    for (popup, lbl) in [
        (PlayerPopup::Queue, "队列"),
        (PlayerPopup::Tune, "变速"),
        (PlayerPopup::Eq, "EQ"),
        (PlayerPopup::Quality, "音质"),
    ] {
        let pw = if mobile { 32.0 } else { 36.0 };
        rx -= pw + 4.0;
        let r = [rx, mid_y, pw, btn_sz];
        canvas.fill(r, if ui.popup == popup { p.accent_soft } else { 0x1EFF_FFFF });
        canvas.text_scaled(lbl, [r[0] + 5.0, r[1] + btn_sz * 0.3], p.text_primary, false, fs * 0.82);
        hits.push(HitZone {
            rect: r,
            action: HitAction::TogglePopup(popup),
        });
    }

    // Volume slider bar on wide screens
    if !mobile && bw > 600.0 {
        let vol_w = 58.0;
        let vol_x = rx - vol_w - 10.0;
        let vol_y = mid_y + btn_sz * 0.5 - 3.0;
        let ratio = (ui.config.master_volume / 2.0).clamp(0.0, 1.0);
        canvas.fill([vol_x, vol_y, vol_w, 6.0], 0x33FF_FFFF);
        canvas.fill([vol_x, vol_y, vol_w * ratio, 6.0], p.accent);
        hits.push(HitZone {
            rect: [vol_x, mid_y, vol_w, btn_sz],
            action: HitAction::VolumeBar { rect: [vol_x, vol_y, vol_w, 6.0] },
        });
    }
}

fn render_popup(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    rect: [f32; 4],
    hits: &mut Vec<HitZone>,
) {
    let [px, py, pw, ph] = rect;
    let p = ui.palette;
    let fs = ui.config.font_scale;
    canvas.fill([px, py, pw, ph], p.panel_elevated);

    match ui.popup {
        PlayerPopup::Quality => {
            canvas.text_scaled("音质选择", [px + 10.0, py + 8.0], p.accent, true, fs);
            for (i, q) in AudioQuality::all().iter().enumerate() {
                let r = [px + 10.0, py + 28.0 + (i as f32) * 24.0, pw - 20.0, 20.0];
                let active = ui.config.preferred_quality == *q;
                canvas.fill(r, if active { p.accent_soft } else { 0x14FF_FFFF });
                canvas.text_scaled(q.label(), [r[0] + 8.0, r[1] + 5.0], p.text_primary, false, fs * 0.9);
                hits.push(HitZone {
                    rect: r,
                    action: HitAction::Dispatch(UiAction::SetQuality(*q)),
                });
            }
        }
        PlayerPopup::Eq => {
            canvas.text_scaled("10段均衡器 (-12dB ~ +12dB)", [px + 10.0, py + 8.0], p.accent, true, fs * 0.92);
            let reset_r = [px + pw - 50.0, py + 6.0, 40.0, 18.0];
            canvas.fill(reset_r, 0x26FF_FFFF);
            canvas.text_scaled("重置", [reset_r[0] + 8.0, reset_r[1] + 4.0], p.text_primary, false, fs * 0.8);
            hits.push(HitZone {
                rect: reset_r,
                action: HitAction::Dispatch(UiAction::ResetEq),
            });

            // All 11 presets in compact 2-row grid
            let cols = 6;
            let cell_w = (pw - 20.0 - 4.0 * ((cols - 1) as f32)) / (cols as f32);
            for (i, preset) in EqPreset::all().iter().enumerate() {
                let row = i / cols;
                let col = i % cols;
                let r = [
                    px + 10.0 + (col as f32) * (cell_w + 4.0),
                    py + 28.0 + (row as f32) * 21.0,
                    cell_w,
                    18.0,
                ];
                let active = ui.config.eq_preset == *preset;
                canvas.fill(r, if active { p.accent_soft } else { 0x16FF_FFFF });
                canvas.text_scaled(
                    preset.label(),
                    [r[0] + 4.0, r[1] + 4.0],
                    if active { p.accent } else { p.text_primary },
                    false,
                    fs * 0.75,
                );
                hits.push(HitZone {
                    rect: r,
                    action: HitAction::Dispatch(UiAction::SetEqPreset(*preset)),
                });
            }

            // 10 interactive vertical EQ fader sliders
            let slider_top = py + 78.0;
            let slider_h = (ph - 104.0).max(64.0);
            let band_w = (pw - 24.0) / 10.0;
            let zero_y = slider_top + slider_h * 0.5;
            canvas.fill([px + 12.0, zero_y, pw - 24.0, 1.0], 0x44FF_FFFF);

            for band in 0..10 {
                let bx = px + 12.0 + (band as f32) * band_w;
                let track_x = bx + band_w * 0.5 - 3.0;
                let track_rect = [bx, slider_top, band_w, slider_h];
                canvas.fill([track_x, slider_top, 6.0, slider_h], 0x22FF_FFFF);

                let db = ui.config.eq_custom_gains_db[band].clamp(-12.0, 12.0);
                let norm = (db + 12.0) / 24.0; // 0.0 bottom (-12dB) .. 1.0 top (+12dB)
                let knob_y = slider_top + (1.0 - norm) * slider_h;
                let fill_top = knob_y.min(zero_y);
                let fill_h = (knob_y - zero_y).abs().max(2.0);
                canvas.fill([track_x, fill_top, 6.0, fill_h], p.accent);
                canvas.fill([track_x - 3.0, knob_y - 3.0, 12.0, 6.0], p.text_primary);

                canvas.text_scaled(
                    EQ_BAND_LABELS[band],
                    [bx + 3.0, slider_top + slider_h + 6.0],
                    p.text_muted,
                    false,
                    fs * 0.7,
                );
                hits.push(HitZone {
                    rect: track_rect,
                    action: HitAction::EqBandSlider { band, rect: track_rect },
                });
            }
        }
        PlayerPopup::Tune => {
            canvas.text_scaled("变速 / 升降调 / 声学环境", [px + 10.0, py + 8.0], p.accent, true, fs * 0.92);
            let reset_r = [px + pw - 50.0, py + 6.0, 40.0, 18.0];
            canvas.fill(reset_r, 0x26FF_FFFF);
            canvas.text_scaled("重置", [reset_r[0] + 8.0, reset_r[1] + 4.0], p.text_primary, false, fs * 0.8);
            hits.push(HitZone { rect: reset_r, action: HitAction::ResetTuning });

            // Speed controls
            let sy = py + 32.0;
            canvas.text_scaled(
                &format!("倍速: {:.2}x", ui.current_tuning.speed),
                [px + 12.0, sy + 4.0],
                p.text_primary,
                false,
                fs * 0.9,
            );
            let s_dec = [px + pw - 86.0, sy, 34.0, 20.0];
            let s_inc = [px + pw - 46.0, sy, 34.0, 20.0];
            canvas.fill(s_dec, 0x24FF_FFFF);
            canvas.text_scaled("-", [s_dec[0] + 14.0, s_dec[1] + 4.0], p.text_primary, false, fs);
            canvas.fill(s_inc, 0x24FF_FFFF);
            canvas.text_scaled("+", [s_inc[0] + 14.0, s_inc[1] + 4.0], p.text_primary, false, fs);
            hits.push(HitZone { rect: s_dec, action: HitAction::AdjustSpeed(-0.05) });
            hits.push(HitZone { rect: s_inc, action: HitAction::AdjustSpeed(0.05) });

            // Pitch controls
            let pty = py + 58.0;
            canvas.text_scaled(
                &format!("升降调: {:+} 半音", ui.current_tuning.pitch_semitones),
                [px + 12.0, pty + 4.0],
                p.text_primary,
                false,
                fs * 0.9,
            );
            let p_dec = [px + pw - 86.0, pty, 34.0, 20.0];
            let p_inc = [px + pw - 46.0, pty, 34.0, 20.0];
            canvas.fill(p_dec, 0x24FF_FFFF);
            canvas.text_scaled("-", [p_dec[0] + 14.0, p_dec[1] + 4.0], p.text_primary, false, fs);
            canvas.fill(p_inc, 0x24FF_FFFF);
            canvas.text_scaled("+", [p_inc[0] + 14.0, p_inc[1] + 4.0], p.text_primary, false, fs);
            hits.push(HitZone { rect: p_dec, action: HitAction::AdjustPitch(-1) });
            hits.push(HitZone { rect: p_inc, action: HitAction::AdjustPitch(1) });

            // 5 Acoustics presets
            for (i, ac) in [
                AcousticsPreset::Off,
                AcousticsPreset::Room,
                AcousticsPreset::Hall,
                AcousticsPreset::Cave,
                AcousticsPreset::Underwater,
            ]
            .into_iter()
            .enumerate()
            {
                let r = [px + 10.0, py + 88.0 + (i as f32) * 24.0, pw - 20.0, 20.0];
                let active = ui.config.acoustics == ac;
                canvas.fill(r, if active { p.accent_soft } else { 0x14FF_FFFF });
                canvas.text_scaled(ac.label(), [r[0] + 8.0, r[1] + 4.0], p.text_primary, false, fs * 0.86);
                hits.push(HitZone {
                    rect: r,
                    action: HitAction::Dispatch(UiAction::SetAcoustics(ac)),
                });
            }
        }
        PlayerPopup::Queue => {
            canvas.text_scaled(
                &format!("播放队列 ({} 首)", ui.personal_queue.len()),
                [px + 10.0, py + 8.0],
                p.accent,
                true,
                fs * 0.92,
            );
            let mode_r = [px + pw - 96.0, py + 6.0, 42.0, 18.0];
            canvas.fill(mode_r, p.accent_soft);
            canvas.text_scaled(ui.play_mode.label(), [mode_r[0] + 8.0, mode_r[1] + 4.0], p.accent, false, fs * 0.8);
            hits.push(HitZone {
                rect: mode_r,
                action: HitAction::Dispatch(UiAction::TogglePlayMode),
            });

            let clr_r = [px + pw - 48.0, py + 6.0, 38.0, 18.0];
            canvas.fill(clr_r, 0x33EF_5350);
            canvas.text_scaled("清空", [clr_r[0] + 8.0, clr_r[1] + 4.0], p.danger, false, fs * 0.8);
            hits.push(HitZone {
                rect: clr_r,
                action: HitAction::Dispatch(UiAction::ClearQueue),
            });

            if ui.personal_queue.is_empty() {
                canvas.text_scaled("队列为空", [px + 14.0, py + 40.0], p.text_muted, false, fs * 0.9);
            } else {
                for (i, tr) in ui.personal_queue.iter().take(7).enumerate() {
                    let y = py + 32.0 + (i as f32) * 25.0;
                    let is_cur = i == ui.personal_queue_index;
                    canvas.fill(
                        [px + 10.0, y, pw - 44.0, 22.0],
                        if is_cur { p.accent_soft } else { 0x12FF_FFFF },
                    );
                    canvas.text_scaled(
                        &format!("{} - {}", tr.title, tr.artist),
                        [px + 16.0, y + 6.0],
                        if is_cur { p.accent } else { p.text_primary },
                        false,
                        fs * 0.84,
                    );
                    hits.push(HitZone {
                        rect: [px + 10.0, y, pw - 44.0, 22.0],
                        action: HitAction::Dispatch(UiAction::PlayQueueIndex(i)),
                    });
                    let rm_r = [px + pw - 30.0, y, 20.0, 22.0];
                    canvas.fill(rm_r, 0x22EF_5350);
                    canvas.text_scaled("×", [rm_r[0] + 6.0, y + 5.0], p.danger, false, fs * 0.85);
                    hits.push(HitZone {
                        rect: rm_r,
                        action: HitAction::Dispatch(UiAction::RemoveQueueIndex(i)),
                    });
                }
            }
        }
        PlayerPopup::None => {}
    }
}

fn render_modal(
    canvas: &mut dyn UiCanvas,
    ui: &UiState,
    server: &ServerChannelState,
    size: [f32; 2],
    now_ms: u64,
    btn_h: f32,
    hits: &mut Vec<HitZone>,
) {
    let [w, h] = size;
    let p = ui.palette;
    let fs = ui.config.font_scale;
    canvas.fill([0.0, 0.0, w, h], 0x9900_0000);

    let is_qr = matches!(ui.modal, ModalState::QrLogin { .. });
    let mw = (w - 40.0).min(if is_qr { 280.0 } else { 310.0 });
    let mh = if is_qr { 276.0 } else { 174.0 };
    let mx = (w - mw) * 0.5;
    let my = (h - mh) * 0.5;
    canvas.fill([mx, my, mw, mh], p.panel_elevated);

    if let Some(active) = &server.active_quote {
        let rem = active.remaining_secs(now_ms);
        canvas.text_scaled("全服点歌付费确认", [mx + 16.0, my + 14.0], p.accent, true, fs * 1.1);
        canvas.text_scaled(
            &format!("歌曲: {} - {}", active.quote.title, active.quote.artist),
            [mx + 16.0, my + 42.0],
            p.text_primary,
            false,
            fs,
        );
        canvas.text_scaled(
            &format!("费用: {:.2} {} · 剩余 {}s", active.quote.cost, active.quote.currency, rem),
            [mx + 16.0, my + 64.0],
            p.vip_gold,
            false,
            fs,
        );
        let ok_r = [mx + 16.0, my + mh - btn_h - 14.0, (mw - 42.0) * 0.5, btn_h];
        let cancel_r = [mx + mw * 0.5 + 5.0, my + mh - btn_h - 14.0, (mw - 42.0) * 0.5, btn_h];
        canvas.fill(ok_r, p.success);
        canvas.text_scaled("确认支付", [ok_r[0] + 24.0, ok_r[1] + 8.0], p.text_primary, false, fs);
        canvas.fill(cancel_r, 0x33FF_FFFF);
        canvas.text_scaled("取消", [cancel_r[0] + 38.0, cancel_r[1] + 8.0], p.text_secondary, false, fs);
        hits.push(HitZone { rect: ok_r, action: HitAction::Dispatch(UiAction::ConfirmServerFee) });
        hits.push(HitZone { rect: cancel_r, action: HitAction::Dispatch(UiAction::CancelServerFee) });
        return;
    }

    match &ui.modal {
        ModalState::PersonalPlayConfirm { pending_track } => {
            canvas.text_scaled("正在收听全服音乐频道", [mx + 16.0, my + 14.0], p.accent, true, fs * 1.05);
            canvas.text_scaled(
                &format!("是否退出全服频道并播放《{}》？", pending_track.title),
                [mx + 16.0, my + 46.0],
                p.text_primary,
                false,
                fs * 0.92,
            );
            let ok_r = [mx + 16.0, my + mh - btn_h - 14.0, (mw - 42.0) * 0.5, btn_h];
            let cancel_r = [mx + mw * 0.5 + 5.0, my + mh - btn_h - 14.0, (mw - 42.0) * 0.5, btn_h];
            canvas.fill(ok_r, p.accent);
            canvas.text_scaled("退出并播放", [ok_r[0] + 18.0, ok_r[1] + 8.0], 0xFF0A_0E16, false, fs);
            canvas.fill(cancel_r, 0x33FF_FFFF);
            canvas.text_scaled("取消", [cancel_r[0] + 38.0, cancel_r[1] + 8.0], p.text_secondary, false, fs);
            hits.push(HitZone {
                rect: ok_r,
                action: HitAction::Dispatch(UiAction::ConfirmPersonalPlay(pending_track.clone())),
            });
            hits.push(HitZone { rect: cancel_r, action: HitAction::CloseModal });
        }
        ModalState::TrackContextMenu { track } => {
            canvas.text_scaled(&track.title, [mx + 16.0, my + 12.0], p.accent, true, fs);
            let play_r = [mx + 16.0, my + 36.0, mw - 32.0, btn_h];
            let enq_r = [mx + 16.0, my + 42.0 + btn_h, mw - 32.0, btn_h];
            let req_r = [mx + 16.0, my + 48.0 + btn_h * 2.0, mw - 32.0, btn_h];
            canvas.fill(play_r, p.accent_soft);
            canvas.text_scaled("立即播放（个人模式）", [play_r[0] + 12.0, play_r[1] + 7.0], p.text_primary, false, fs);
            canvas.fill(enq_r, 0x22FF_FFFF);
            canvas.text_scaled("添加到个人播放队列", [enq_r[0] + 12.0, enq_r[1] + 7.0], p.text_primary, false, fs);
            canvas.fill(req_r, 0x26FF_FFFF);
            canvas.text_scaled("点播到全服音乐频道", [req_r[0] + 12.0, req_r[1] + 7.0], p.text_primary, false, fs);
            hits.push(HitZone { rect: play_r, action: HitAction::Dispatch(UiAction::PlayPersonalTrack(track.clone())) });
            hits.push(HitZone { rect: enq_r, action: HitAction::Dispatch(UiAction::EnqueuePersonalTrack(track.clone())) });
            hits.push(HitZone { rect: req_r, action: HitAction::Dispatch(UiAction::RequestServerSong(track.song.clone())) });
        }
        ModalState::QrLogin { session, for_server } => {
            let hdr = if *for_server {
                format!("{} 扫码共享全服 VIP", session.source.display_name())
            } else {
                format!("{} 扫码登录", session.source.display_name())
            };
            canvas.text_scaled(&hdr, [mx + 16.0, my + 12.0], p.accent, true, fs);

            // Render actual scannable QR pixel matrix with 2-module white quiet zone
            let qr_box = 168.0;
            let qx = mx + (mw - qr_box) * 0.5;
            let qy = my + 34.0;
            canvas.fill([qx, qy, qr_box, qr_box], 0xFFFF_FFFF);
            if let Some(matrix) = encode_qr(&session.qr_url) {
                let quiet = 2usize;
                let total_cells = matrix.size + quiet * 2;
                let cell = (qr_box / total_cells as f32).floor().max(1.0);
                let draw_sz = cell * (total_cells as f32);
                let ox = qx + (qr_box - draw_sz) * 0.5;
                let oy = qy + (qr_box - draw_sz) * 0.5;
                for row in 0..matrix.size {
                    for col in 0..matrix.size {
                        if matrix.is_dark(col, row) {
                            canvas.fill(
                                [
                                    ox + ((col + quiet) as f32) * cell,
                                    oy + ((row + quiet) as f32) * cell,
                                    cell,
                                    cell,
                                ],
                                0xFF0A_0A0A,
                            );
                        }
                    }
                }
            } else {
                canvas.text_scaled("二维码生成失败", [qx + 34.0, qy + 78.0], 0xFF22_2222, false, fs);
            }

            canvas.text_scaled(
                &ui.qr_status_text,
                [mx + 16.0, qy + qr_box + 8.0],
                p.text_secondary,
                false,
                fs * 0.85,
            );
            let close_r = [mx + 16.0, my + mh - btn_h - 10.0, mw - 32.0, btn_h];
            canvas.fill(close_r, 0x33FF_FFFF);
            canvas.text_scaled("关闭", [close_r[0] + mw * 0.4, close_r[1] + 7.0], p.text_primary, false, fs);
            hits.push(HitZone { rect: close_r, action: HitAction::CloseModal });
        }
        _ => {}
    }
}

/// Render in-game HUD overlays: Song Card (with cover & mini spectrum), Dynamic Island, and Cockpit Lyrics.
pub fn render_hud(canvas: &mut dyn UiCanvas, ui: &UiState, server: &ServerChannelState) {
    if !ui.is_playing && ui.current_track_title.is_empty() {
        return;
    }
    let [w, h] = canvas.size();
    let p = ui.palette;
    let fs = ui.config.font_scale;

    // 1. Song Card (top-left glass card with cover art + live mini spectrum + progress bar)
    if ui.config.hud.song_card_enabled {
        let cw = 212.0;
        let ch = 48.0;
        canvas.fill([10.0, 10.0, cw, ch], p.glass_bar);
        let prog = if ui.duration_ms > 0 {
            (ui.position_ms as f32 / ui.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        canvas.fill([10.0, 10.0 + ch - 2.0, cw * prog, 2.0], p.accent);

        let cov_r = [14.0, 14.0, 36.0, 36.0];
        let drew = ui
            .current_track_cover_sprite
            .as_deref()
            .is_some_and(|s| canvas.sprite(s, [0.0, 0.0, 1.0, 1.0], cov_r, None));
        if !drew {
            canvas.fill(cov_r, p.accent_soft);
            canvas.text_scaled("♪", [27.0, 24.0], p.accent, true, fs);
        }
        canvas.text_scaled(&ui.current_track_title, [56.0, 16.0], p.text_primary, true, fs * 0.9);
        let meta = if server.joined {
            format!("全服 · {}", ui.current_track_artist)
        } else {
            ui.current_track_artist.clone()
        };
        canvas.text_scaled(&meta, [56.0, 30.0], p.text_secondary, false, fs * 0.78);

        // 4 miniature spectrum bars on right edge of Song Card
        for i in 0..4 {
            let e = ui.spectrum_bars[i * 4];
            let bh = (e * 18.0).max(2.0);
            canvas.fill([cw - 14.0 + (i as f32) * 4.5, 42.0 - bh, 3.0, bh], p.accent);
        }
    }

    // 2. Dynamic Island (top-center pill with animated mini EQ)
    if ui.config.hud.dynamic_island_enabled {
        let label = format!("♪ {} - {}", ui.current_track_title, ui.current_track_artist);
        let iw = (canvas.text_width(&label) * fs * 0.88 + 38.0).clamp(120.0, w * 0.55);
        let ix = (w - iw) * 0.5;
        canvas.fill([ix, 8.0, iw, 20.0], 0xDD0B_0E15);
        canvas.text_scaled(&label, [ix + 10.0, 13.0], p.accent, true, fs * 0.88);
        for i in 0..3 {
            let e = ui.spectrum_bars[i * 5 + 1];
            let bh = (e * 11.0).max(2.0);
            canvas.fill([ix + iw - 18.0 + (i as f32) * 4.0, 23.0 - bh, 2.5, bh], p.accent);
        }
    }

    // 3. Built-in Animated Subtitles: Side Cockpit + TextFlash + Bottom Karaoke
    render_side_cockpit_lyrics(canvas, ui);
    render_text_flash(canvas, ui);
    render_bottom_karaoke_lyrics(canvas, ui);
}

/// Render Main Menu (`title` screen) floating Now Playing capsule.
pub fn render_main_menu_widget(canvas: &mut dyn UiCanvas, ui: &UiState) {
    if !ui.config.hud.main_menu_widget_enabled || ui.current_track_title.is_empty() {
        return;
    }
    let [w, _h] = canvas.size();
    let p = ui.palette;
    let fs = ui.config.font_scale;
    let mw = 200.0;
    let mx = w - mw - 10.0;
    canvas.fill([mx, 10.0, mw, 36.0], p.glass_bar);
    canvas.text_scaled(
        &format!("♪ {}", ui.current_track_title),
        [mx + 10.0, 15.0],
        p.accent,
        true,
        fs * 0.9,
    );
    canvas.text_scaled(&ui.current_track_artist, [mx + 10.0, 27.0], p.text_secondary, false, fs * 0.8);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NullCanvas;
    impl UiCanvas for NullCanvas {
        fn size(&self) -> [f32; 2] { [420.0, 800.0] }
        fn fill(&mut self, _: [f32; 4], _: u32) {}
        fn fill_gradient(&mut self, _: [f32; 4], _: u32, _: u32) {}
        fn text(&mut self, _: &str, _: [f32; 2], _: u32, _: bool) {}
        fn text_scaled(&mut self, _: &str, _: [f32; 2], _: u32, _: bool, _: f32) {}
        fn text_width(&self, s: &str) -> f32 { s.chars().count() as f32 * 6.0 }
        fn sprite(&mut self, _: &str, _: [f32; 4], _: [f32; 4], _: Option<u32>) -> bool { false }
        fn blur_behind(&mut self) {}
    }

    #[test]
    fn renders_mobile_screen_and_produces_hit_zones() {
        let mut c = NullCanvas;
        let mut ui = UiState::default();
        let server = ServerChannelState::default();
        let hits = render_screen(&mut c, &mut ui, &server, 1_000);
        assert!(!hits.is_empty());
    }
}
