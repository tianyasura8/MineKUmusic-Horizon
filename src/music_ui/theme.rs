//! Liquid-Glass dark UI theme & dynamic cover-art accent color extraction.

/// Packed 0xAARRGGBB color palette for the MineKUmusic Liquid-Glass UI.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub backdrop: u32,
    pub panel_bg: u32,
    pub panel_elevated: u32,
    pub glass_bar: u32,
    pub border: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub danger: u32,
    pub success: u32,
    pub vip_gold: u32,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::with_accent(0xFF4F_C3F7) // Crisp sky-cyan default accent
    }
}

impl ThemePalette {
    pub fn with_accent(accent_rgb: u32) -> Self {
        let rgb = accent_rgb & 0x00FF_FFFF;
        Self {
            backdrop: 0xCC0D_1017,
            panel_bg: 0xE614_1924,
            panel_elevated: 0xF01C_2333,
            glass_bar: 0xEB18_1E2B,
            border: 0x38FF_FFFF,
            text_primary: 0xFFF4_F7FB,
            text_secondary: 0xFFB8_C2D4,
            text_muted: 0xFF7B_879D,
            accent: 0xFF00_0000 | rgb,
            accent_soft: 0x4400_0000 | rgb,
            danger: 0xFFEF_5350,
            success: 0xFF66_BB6A,
            vip_gold: 0xFFFF_CA28,
        }
    }
}

/// Extract a vibrant, readable accent color (0xFFRRGGBB) from RGBA8 cover art bytes.
pub fn extract_accent_from_rgba(rgba: &[u8]) -> u32 {
    if rgba.len() < 4 {
        return ThemePalette::default().accent;
    }
    let mut r_sum = 0u64;
    let mut g_sum = 0u64;
    let mut b_sum = 0u64;
    let mut count = 0u64;

    // Sample every 16th pixel for fast mobile execution.
    for px in rgba.chunks_exact(4).step_by(16) {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        if a < 128 {
            continue;
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        // Prefer moderately saturated pixels over gray/black/white borders.
        if max_c.saturating_sub(min_c) >= 24 && max_c >= 48 {
            r_sum += r as u64;
            g_sum += g as u64;
            b_sum += b as u64;
            count += 1;
        }
    }

    if count == 0 {
        return ThemePalette::default().accent;
    }
    let mut r = (r_sum / count) as f32;
    let mut g = (g_sum / count) as f32;
    let mut b = (b_sum / count) as f32;

    // Lift dark accents so they remain crisp on dark liquid-glass surfaces.
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 110.0 && luma > 1.0 {
        let scale = (125.0 / luma).min(2.2);
        r = (r * scale).min(245.0);
        g = (g * scale).min(245.0);
        b = (b * scale).min(245.0);
    }

    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}
