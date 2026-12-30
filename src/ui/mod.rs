//! 阶段二交互式骨架界面：
//! - 所有 4 个上游模块开关可在界面里直接点击切换（驱动真实 `ModuleRegistry` + `ConfigTree` + 后台原子写盘）；
//! - 开关滑块、悬停高亮与顶部律动彩条均有平滑插值动画（基于 `game_time_delta_ticks` 和 `partial_tick`）；
//! - 显示真实的后台线程池统计、网络通道缓冲统计和配置加载/保存状态；
//! - 布局与命中测试是纯函数，单元测试可脱离游戏独立验证几何一致性。

use mod_api::DrawContext;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelLayout {
    pub panel: [f32; 4],
    pub row_rects: [[f32; 4]; 4],
    pub toggle_rects: [[f32; 4]; 4],
    pub save_button: [f32; 4],
    pub close_button: [f32; 4],
    pub status_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    ToggleModule(usize),
    SaveNow,
    Close,
}

fn rect_contains(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

/// 按窗口 GUI 像素尺寸居中布局面板。对极小窗口做安全回退（不 panic、不产生负宽高）。
pub fn compute_layout(win_w: f32, win_h: f32) -> PanelLayout {
    let win_w = if win_w.is_finite() { win_w.max(280.0) } else { 854.0 };
    let win_h = if win_h.is_finite() { win_h.max(300.0) } else { 480.0 };

    let panel_w = (win_w - 32.0).min(600.0).max(248.0);
    let panel_h = (win_h - 28.0).min(430.0).max(276.0);
    let px = ((win_w - panel_w) * 0.5).max(4.0);
    let py = ((win_h - panel_h) * 0.5).max(4.0);

    let mut row_rects = [[0.0f32; 4]; 4];
    let mut toggle_rects = [[0.0f32; 4]; 4];
    for i in 0..4 {
        let ry = py + 66.0 + (i as f32) * 42.0;
        let rw = (panel_w - 28.0).max(180.0);
        row_rects[i] = [px + 14.0, ry, rw, 36.0];
        let track_w = 54.0;
        let track_h = 20.0;
        toggle_rects[i] = [px + 14.0 + rw - track_w - 10.0, ry + 8.0, track_w, track_h];
    }

    let button_y = py + panel_h - 40.0;
    let save_button = [px + 14.0, button_y, 122.0, 26.0];
    let close_button = [px + panel_w - 14.0 - 122.0, button_y, 122.0, 26.0];
    let status_y = py + panel_h - 52.0 - 16.0;

    PanelLayout {
        panel: [px, py, panel_w, panel_h],
        row_rects,
        toggle_rects,
        save_button,
        close_button,
        status_y,
    }
}

pub fn hit_test(layout: &PanelLayout, mouse: [f32; 2]) -> Option<HitTarget> {
    let [mx, my] = mouse;
    if !rect_contains(layout.panel, mx, my) {
        return None;
    }
    if rect_contains(layout.save_button, mx, my) {
        return Some(HitTarget::SaveNow);
    }
    if rect_contains(layout.close_button, mx, my) {
        return Some(HitTarget::Close);
    }
    for i in 0..layout.row_rects.len() {
        if rect_contains(layout.row_rects[i], mx, my) {
            return Some(HitTarget::ToggleModule(i));
        }
    }
    None
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| -> u32 {
        let ca = ((a >> shift) & 0xFF) as f32;
        let cb = ((b >> shift) & 0xFF) as f32;
        lerp(ca, cb, t).round() as u32
    };
    (channel(24) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// 帧率无关的指数平滑系数。
pub fn smooth_factor(dt_secs: f32, speed: f32) -> f32 {
    if !dt_secs.is_finite() || dt_secs <= 0.0 {
        return 0.0;
    }
    let dt = dt_secs.min(0.1);
    1.0 - (-speed * dt).exp()
}

#[derive(Default)]
pub struct UiVisualState {
    pub toggle_mix: Vec<f32>,
    pub hover_mix: Vec<f32>,
    pub initialized: bool,
}

impl UiVisualState {
    pub fn advance(
        &mut self,
        targets: &[bool],
        mouse: [f32; 2],
        layout: &PanelLayout,
        dt_secs: f32,
    ) {
        let n = targets.len().min(4);
        if self.toggle_mix.len() != n {
            self.toggle_mix = vec![0.0; n];
            self.hover_mix = vec![0.0; n];
            self.initialized = false;
        }
        if !self.initialized {
            for i in 0..n {
                self.toggle_mix[i] = if targets[i] { 1.0 } else { 0.0 };
            }
            self.initialized = true;
        }
        let hovered_idx = match hit_test(layout, mouse) {
            Some(HitTarget::ToggleModule(i)) => Some(i),
            _ => None,
        };
        let k = smooth_factor(dt_secs, 14.0).max(0.12);
        for i in 0..n {
            let target_toggle = if targets[i] { 1.0 } else { 0.0 };
            self.toggle_mix[i] = lerp(self.toggle_mix[i], target_toggle, k);
            let target_hover = if hovered_idx == Some(i) { 1.0 } else { 0.0 };
            self.hover_mix[i] = lerp(self.hover_mix[i], target_hover, k);
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModuleRowSnapshot {
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub struct UiRenderSnapshot {
    pub game_line: String,
    pub config_status: String,
    pub error_line: Option<String>,
    pub pool_line: String,
    pub network_line: String,
    pub rows: Vec<ModuleRowSnapshot>,
    pub toggle_mix: Vec<f32>,
    pub hover_mix: Vec<f32>,
    pub phase_ticks: f32,
}

/// 把过长的单行文本按实际像素宽度截断并追加省略号，避免溢出面板边界。
fn fit_text(draw: &dyn DrawContext, text: &str, max_w: f32) -> String {
    if max_w <= 8.0 {
        return String::new();
    }
    if draw.text_width(text) <= max_w {
        return text.to_owned();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if draw.text_width(&candidate) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

const ACCENT_PINK: u32 = 0xFFF28CAE;
const ACCENT_BLUE: u32 = 0xFF8EC5FF;
const ACCENT_MINT: u32 = 0xFF7BE0B8;

pub fn render_screen(
    draw: &mut dyn DrawContext,
    layout: &PanelLayout,
    snap: &UiRenderSnapshot,
) {
    let [win_w, win_h] = draw.size();
    // 背景半透明渐变遮罩 + 面板卡片。
    draw.fill_gradient([0.0, 0.0, win_w, win_h], 0xA8101320, 0xD8101320);
    let [px, py, pw, ph] = layout.panel;

    draw.fill([px - 2.0, py - 2.0, pw + 4.0, ph + 4.0], 0xC8455678);
    draw.fill(layout.panel, 0xF21A2030);

    // 顶部流动律动彩条（使用 partial_tick 插值的平滑相位，无跳帧）。
    if draw.push_clip([px, py, pw, 4.0]).is_ok() {
        let t = snap.phase_ticks * 0.045;
        for seg in 0..12 {
            let sx = px + (seg as f32) * (pw / 12.0);
            let wave = ((t + seg as f32 * 0.45).sin() + 1.0) * 0.5;
            let color = lerp_color(ACCENT_PINK, ACCENT_BLUE, wave);
            draw.fill([sx, py, pw / 12.0 + 1.0, 4.0], color);
        }
        let _ = draw.pop_clip();
    }

    draw.text_scaled("MineKU Music", [px + 18.0, py + 14.0], 0xFFFFFFFF, true, 1.6);
    draw.text(
        "Horizon (Rust Minecraft) 原生移植 · 阶段二骨架（可交互配置）",
        [px + 18.0, py + 40.0],
        0xFFB4C2DC,
        false,
    );

    // 4 个模块行：真实开关状态 + 平滑滑块动画 + 悬停渐变。
    let row_labels = [
        "NeteaseMusic  主播放器与点歌入口",
        "Lyrics  3D 空间歌词 / 文字动效",
        "DynamicIsland  灵动岛切歌通知",
        "SongCard  悬浮歌曲卡片",
    ];
    for i in 0..layout.row_rects.len() {
        let r = layout.row_rects[i];
        let enabled = snap.rows.get(i).map(|row| row.enabled).unwrap_or(false);
        let hmix = snap.hover_mix.get(i).copied().unwrap_or(0.0);
        let tmix = snap.toggle_mix.get(i).copied().unwrap_or(if enabled { 1.0 } else { 0.0 });

        let card_bg = lerp_color(0xFF232C42, 0xFF314060, hmix);
        draw.fill(r, card_bg);
        // 左侧色条表示启用态。
        draw.fill([r[0], r[1], 3.0, r[3]], lerp_color(0xFF3A465E, ACCENT_PINK, tmix));

        let desc = row_labels.get(i).copied().unwrap_or("");
        let dynamic_label;
        let label = match snap.rows.get(i) {
            Some(row) if !row.name.is_empty() => {
                let suffix = desc.split_once(' ').map(|(_, s)| s).unwrap_or(desc);
                dynamic_label = format!("{}  {}", row.name, suffix);
                dynamic_label.as_str()
            }
            _ => desc,
        };
        draw.text(
            label,
            [r[0] + 12.0, r[1] + 12.0],
            lerp_color(0xFFB4C2DC, 0xFFFFFFFF, tmix.max(0.4)),
            false,
        );
        let state_text = if enabled { "已开启" } else { "已关闭" };
        draw.text(
            state_text,
            [r[0] + r[2] - 112.0, r[1] + 12.0],
            if enabled { ACCENT_MINT } else { 0xFF8A95AD },
            false,
        );

        // 滑块轨道与圆角感滑钮。
        let tr = layout.toggle_rects[i];
        let track_bg = lerp_color(0xFF394258, ACCENT_PINK, tmix);
        draw.fill(tr, track_bg);
        let knob_w = 16.0;
        let travel = (tr[2] - knob_w - 8.0).max(0.0);
        let knob_x = tr[0] + 4.0 + travel * tmix;
        draw.fill(
            [knob_x, tr[1] + 4.0, knob_w, tr[3] - 8.0],
            0xFFFFFFFF,
        );
    }

    // 状态信息区：放在第 4 行下方与按钮上方之间，动态计算行距避免小窗口重叠。
    let max_text_w = (pw - 32.0).max(40.0);
    let text_x = px + 18.0;
    let status_top = layout.row_rects[3][1] + layout.row_rects[3][3] + 8.0;
    let status_bottom = layout.save_button[1] - 6.0;
    let line_count = if snap.error_line.is_some() { 5.0 } else { 4.5 };
    let line_step = if status_bottom > status_top {
        ((status_bottom - status_top) / line_count).clamp(9.0, 13.0)
    } else {
        9.0
    };
    let mut y = status_top;
    let lines: Vec<(String, u32)> = vec![
        (snap.game_line.clone(), 0xFF9FB0D0),
        (snap.config_status.clone(), 0xFFE6ECF8),
        (snap.pool_line.clone(), 0xFF9FB0D0),
        (snap.network_line.clone(), 0xFF9FB0D0),
    ];
    for (line, color) in lines {
        let fitted = fit_text(draw, &line, max_text_w);
        draw.text(&fitted, [text_x, y], color, false);
        y += line_step;
    }
    if let Some(err) = &snap.error_line {
        draw.text(&fit_text(draw, err, max_text_w), [text_x, y], 0xFFFF8C8C, false);
    }

    // 底部按钮：立即保存（后台原子写盘）、关闭（Esc 同效）。
    draw_button(draw, layout.save_button, "立即保存配置", ACCENT_MINT);
    draw_button(draw, layout.close_button, "关闭界面 (Esc)", 0xFFFFB4C8);
}

fn draw_button(draw: &mut dyn DrawContext, rect: [f32; 4], label: &str, accent: u32) {
    draw.fill(rect, lerp_color(accent, 0xFF2A344A, 0.72));
    let tw = draw.text_width(label);
    let tx = rect[0] + ((rect[2] - tw) * 0.5).max(4.0);
    let ty = rect[1] + (rect[3] - 9.0) * 0.5;
    draw.text(label, [tx, ty], 0xFFFFFFFF, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_rows_do_not_overlap_and_buttons_stay_inside_panel() {
        for (w, h) in [(854.0, 480.0), (320.0, 320.0), (1920.0, 1080.0)] {
            let layout = compute_layout(w, h);
            assert!(layout.panel[2] > 0.0 && layout.panel[3] > 0.0);
            for i in 1..4 {
                let prev_bottom = layout.row_rects[i - 1][1] + layout.row_rects[i - 1][3];
                assert!(layout.row_rects[i][1] >= prev_bottom, "rows must not overlap");
            }
            assert!(layout.save_button[1] + layout.save_button[3] <= layout.panel[1] + layout.panel[3]);
            assert!(layout.close_button[0] >= layout.panel[0]);
            assert!(layout.close_button[0] + layout.close_button[2] <= layout.panel[0] + layout.panel[2]);
        }
    }

    #[test]
    fn hit_test_maps_points_to_expected_targets() {
        let layout = compute_layout(854.0, 480.0);
        for i in 0..4 {
            let r = layout.row_rects[i];
            let center = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
            assert_eq!(hit_test(&layout, center), Some(HitTarget::ToggleModule(i)));
            // 点击开关滑钮区域也落在该行命中内
            let tr = layout.toggle_rects[i];
            let tr_center = [tr[0] + tr[2] * 0.5, tr[1] + tr[3] * 0.5];
            assert_eq!(hit_test(&layout, tr_center), Some(HitTarget::ToggleModule(i)));
        }
        let sb = layout.save_button;
        assert_eq!(
            hit_test(&layout, [sb[0] + 5.0, sb[1] + 5.0]),
            Some(HitTarget::SaveNow)
        );
        let cb = layout.close_button;
        assert_eq!(
            hit_test(&layout, [cb[0] + 5.0, cb[1] + 5.0]),
            Some(HitTarget::Close)
        );
        assert_eq!(hit_test(&layout, [-50.0, -50.0]), None);
    }

    #[test]
    fn visual_state_converges_smoothly_toward_toggle_targets() {
        let layout = compute_layout(854.0, 480.0);
        let mut vis = UiVisualState::default();
        let targets = [true, true, false, false];
        vis.advance(&targets, [-100.0, -100.0], &layout, 1.0 / 60.0);
        assert!((vis.toggle_mix[0] - 1.0).abs() < 1e-6);
        // 外部改为关闭后，mix 应逐步单调下降而不是瞬跳。
        let mut next = targets;
        next[0] = false;
        let before = vis.toggle_mix[0];
        vis.advance(&next, [-100.0, -100.0], &layout, 1.0 / 60.0);
        assert!(vis.toggle_mix[0] < before && vis.toggle_mix[0] > 0.0);
        for _ in 0..120 {
            vis.advance(&next, [-100.0, -100.0], &layout, 1.0 / 60.0);
        }
        assert!(vis.toggle_mix[0] < 0.01);
    }
}
