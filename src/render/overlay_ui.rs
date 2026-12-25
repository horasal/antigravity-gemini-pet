use crate::config::HudDisplayMode;
use crate::i18n::{
    self, Lang,
};
use crate::pack_source::PackSource;
use crate::puppet::{PET_ANCHOR_X, PET_SEAT_Y, WINDOW_H, WINDOW_W};
use crate::rig_schema::{UiAssetsConfig, UiThemeConfig};
use crate::telemetry::quota::{
    QuotaStatus, format_hud_reset_fallback, format_hud_reset_from,
};
use crate::telemetry::transcript::{LiveStatusKind, TranscriptMetrics, truncate_display_width};
use chrono::Utc;
use cosmic_text::{
    Attrs, Buffer, Color as CtColor, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap, fontdb,
};
use image::{RgbaImage, imageops};
use std::path::Path;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

const UI_SCALE: f32 = 2.0;

pub const HUD_W: f32 = 186.0;
pub const HUD_RING_X: f32 = 35.0;
pub const HUD_RING_R: f32 = 18.5;
pub const HUD_ROW_TOP: f32 = 32.0;
pub const HUD_ROW_STRIDE: f32 = 42.0;
pub const HUD_RING_CENTER_Y_OFFSET: f32 = 21.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedUiTheme {
    pub bubble_text: [u8; 4],
    pub bubble_tail_fill: [u8; 4],
    pub bubble_tail_border: [u8; 4],
    pub hud_title: [u8; 4],
    pub hud_primary: [u8; 4],
    pub hud_secondary: [u8; 4],
    pub hud_status_active: [u8; 4],
    pub hud_ctx_accent: [u8; 4],
    pub hud_quota_accent: [u8; 4],
    pub accent_border: [u8; 4],
    pub menu_tile_bg: [u8; 4],
    pub menu_tile_hover: [u8; 4],
    pub menu_tile_active: [u8; 4],
    pub menu_text: [u8; 4],
    pub ring_ctx: [u8; 4],
    pub ring_cache: [u8; 4],
    pub ring_quota: [u8; 4],
    pub ring_warn: [u8; 4],
    pub ring_crit: [u8; 4],
}

impl Default for ResolvedUiTheme {
    fn default() -> Self {
        Self {
            bubble_text: [44, 34, 72, 255],
            bubble_tail_fill: [248, 243, 255, 244],
            bubble_tail_border: [56, 44, 94, 230],
            hud_title: [248, 222, 160, 255],
            hud_primary: [242, 247, 255, 255],
            hud_secondary: [194, 186, 224, 255],
            hud_status_active: [166, 240, 232, 255],
            hud_ctx_accent: [154, 218, 246, 255],
            hud_quota_accent: [212, 190, 250, 255],
            accent_border: [232, 198, 132, 235],
            menu_tile_bg: [40, 34, 74, 185],
            menu_tile_hover: [82, 68, 138, 225],
            menu_tile_active: [68, 56, 108, 212],
            menu_text: [242, 236, 255, 255],
            ring_ctx: [112, 204, 255, 250],
            ring_cache: [133, 245, 224, 242],
            ring_quota: [189, 148, 255, 250],
            ring_warn: [250, 184, 71, 250],
            ring_crit: [250, 92, 143, 250],
        }
    }
}

impl ResolvedUiTheme {
    pub fn from_config(cfg: Option<&UiThemeConfig>) -> Self {
        let mut t = Self::default();
        let Some(c) = cfg else {
            return t;
        };
        let apply = |slot: &mut [u8; 4], src: Option<&String>| {
            if let Some(hex) = src {
                if let Some(parsed) = parse_hex_rgba(hex) {
                    *slot = parsed;
                }
            }
        };
        apply(&mut t.bubble_text, c.bubble_text.as_ref());
        apply(&mut t.bubble_tail_fill, c.bubble_tail_fill.as_ref());
        apply(&mut t.bubble_tail_border, c.bubble_tail_border.as_ref());
        apply(&mut t.hud_title, c.hud_title.as_ref());
        apply(&mut t.hud_primary, c.hud_primary.as_ref());
        apply(&mut t.hud_secondary, c.hud_secondary.as_ref());
        apply(&mut t.hud_status_active, c.hud_status_active.as_ref());
        apply(&mut t.hud_ctx_accent, c.hud_ctx_accent.as_ref());
        apply(&mut t.hud_quota_accent, c.hud_quota_accent.as_ref());
        apply(&mut t.accent_border, c.accent_border.as_ref());
        apply(&mut t.menu_tile_bg, c.menu_tile_bg.as_ref());
        apply(&mut t.menu_tile_hover, c.menu_tile_hover.as_ref());
        apply(&mut t.menu_tile_active, c.menu_tile_active.as_ref());
        apply(&mut t.menu_text, c.menu_text.as_ref());
        apply(&mut t.ring_ctx, c.ring_ctx.as_ref());
        apply(&mut t.ring_cache, c.ring_cache.as_ref());
        apply(&mut t.ring_quota, c.ring_quota.as_ref());
        apply(&mut t.ring_warn, c.ring_warn.as_ref());
        apply(&mut t.ring_crit, c.ring_crit.as_ref());
        t
    }

    pub fn f32_rgba(c: [u8; 4]) -> [f32; 4] {
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            c[3] as f32 / 255.0,
        ]
    }

    fn ct(c: [u8; 4]) -> CtColor {
        CtColor::rgba(c[0], c[1], c[2], c[3])
    }

    fn skia(c: [u8; 4]) -> Color {
        Color::from_rgba8(c[0], c[1], c[2], c[3])
    }

    fn skia_alpha(c: [u8; 4], alpha: u8) -> Color {
        Color::from_rgba8(c[0], c[1], c[2], alpha)
    }
}

pub fn parse_hex_rgba(hex: &str) -> Option<[u8; 4]> {
    let s = hex.trim().strip_prefix('#')?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some([r, g, b, a])
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiSide {
    Right,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickAction {
    ToggleStayPut,
    FocusAgy,
    ToggleRings,
    ToggleSleep,
    SaySomething,
    QuitApp,
}

#[derive(Debug, Clone, Copy)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px <= self.x + self.w && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UiLayoutRects {
    pub side: UiSide,
    pub menu_rect: RectF,
    pub hud_rect: RectF,
    pub ctx_ring_center: [f32; 2],
    pub quota_ring_center: [f32; 2],
}

/// Computes HUD CTX and 5h quota ring centers in local window coordinates from HUD origin.
pub fn hud_ring_centers(
    hud_x: f32,
    hud_y: f32,
    has_ctx: bool,
    has_quota: bool,
) -> ([f32; 2], [f32; 2]) {
    let ring_x = hud_x + HUD_RING_X;
    let ctx_y = hud_y + HUD_ROW_TOP + HUD_RING_CENTER_Y_OFFSET;
    let quota_y = if has_ctx && has_quota {
        hud_y + HUD_ROW_TOP + HUD_ROW_STRIDE + HUD_RING_CENTER_Y_OFFSET
    } else {
        ctx_y
    };
    ([ring_x, ctx_y], [ring_x, quota_y])
}

impl UiLayoutRects {
    /// Updates the HUD card origin (for smooth carry/glide animation) together with its ring centers.
    pub fn reposition_hud(&mut self, vx: f32, vy: f32, has_ctx: bool, has_quota: bool) {
        self.hud_rect.x = vx;
        self.hud_rect.y = vy;
        let (ctx_ring_center, quota_ring_center) =
            hud_ring_centers(vx, vy, has_ctx, has_quota);
        self.ctx_ring_center = ctx_ring_center;
        self.quota_ring_center = quota_ring_center;
    }
}

pub fn compute_ui_layout(
    pet_screen_x: i32,
    mon_left: i32,
    mon_right: i32,
    scale_factor: f32,
    hud_w: f32,
    hud_h: f32,
    has_ctx: bool,
    has_quota: bool,
    preferred_hud_side: Option<UiSide>,
    hud_offset: [f32; 2],
    side_peek_outside: Option<UiSide>,
) -> UiLayoutRects {
    let sf = scale_factor.max(0.5);
    let win_left_px = pet_screen_x as f32 - PET_ANCHOR_X * sf;
    let local_mon_left = ((mon_left as f32 - win_left_px) / sf + 6.0).max(4.0);
    let local_mon_right = ((mon_right as f32 - win_left_px) / sf - 6.0).min(WINDOW_W as f32 - 4.0);

    // Flip bubble & 2x3 palette to the LEFT when pet approaches monitor right edge
    let space_right = (mon_right - pet_screen_x) as f32 / sf;
    let space_left = (pet_screen_x - mon_left) as f32 / sf;
    let side = if let Some(out_side) = side_peek_outside {
        match out_side {
            UiSide::Right if space_right < 168.0 && space_left >= 220.0 => UiSide::Left,
            UiSide::Left if space_left < 168.0 && space_right >= 220.0 => UiSide::Right,
            _ => out_side,
        }
    } else if space_right < 252.0 && space_left >= 236.0 {
        UiSide::Left
    } else {
        UiSide::Right
    };

    let menu_w = 164.0;
    let menu_h = 172.0;
    let menu_x = if side_peek_outside == Some(side) {
        match side {
            UiSide::Right => {
                let min_out = PET_ANCHOR_X + 8.0;
                if local_mon_right - min_out >= menu_w {
                    (PET_ANCHOR_X + 108.0).clamp(min_out, (local_mon_right - menu_w).max(min_out))
                } else {
                    (PET_ANCHOR_X + 108.0)
                        .clamp(local_mon_left, (local_mon_right - menu_w).max(local_mon_left))
                }
            }
            UiSide::Left => {
                let max_out_right = PET_ANCHOR_X - 8.0;
                if max_out_right - local_mon_left >= menu_w {
                    (PET_ANCHOR_X - 108.0 - menu_w)
                        .clamp(local_mon_left, (max_out_right - menu_w).max(local_mon_left))
                } else {
                    (PET_ANCHOR_X - 108.0 - menu_w)
                        .clamp(local_mon_left, (local_mon_right - menu_w).max(local_mon_left))
                }
            }
        }
    } else {
        let raw_menu_x = match side {
            UiSide::Right => PET_ANCHOR_X + 74.0,
            UiSide::Left => PET_ANCHOR_X - 74.0 - menu_w,
        };
        raw_menu_x.clamp(local_mon_left, (local_mon_right - menu_w).max(local_mon_left))
    };
    let menu_rect = RectF {
        x: menu_x,
        y: 148.0,
        w: menu_w,
        h: menu_h,
    };

    let (hud_x, hud_y) = if let Some(out_side) = side_peek_outside {
        let max_eye_y = (WINDOW_H as f32 - hud_h - 6.0).max(8.0);
        let min_eye_y = 12.0f32.min(max_eye_y);
        let eye_y = ((PET_SEAT_Y - hud_h - 10.0) + hud_offset[1]).clamp(min_eye_y, max_eye_y);
        let tucked_y = (WINDOW_H as f32 - hud_h - 6.0).max(8.0);
        match out_side {
            UiSide::Right => {
                let min_out = PET_ANCHOR_X + 8.0;
                if local_mon_right - min_out >= hud_w {
                    let hx = (PET_ANCHOR_X + 108.0 + hud_offset[0])
                        .clamp(min_out, (local_mon_right - hud_w).max(min_out));
                    let hy = if hx >= PET_ANCHOR_X + 90.0 {
                        eye_y
                    } else {
                        tucked_y
                    };
                    (hx, hy)
                } else {
                    ((local_mon_right - hud_w).max(local_mon_left), tucked_y)
                }
            }
            UiSide::Left => {
                let max_out_right = PET_ANCHOR_X - 8.0;
                if max_out_right - local_mon_left >= hud_w {
                    let hx = (PET_ANCHOR_X - 108.0 - hud_w + hud_offset[0])
                        .clamp(local_mon_left, (max_out_right - hud_w).max(local_mon_left));
                    let hy = if hx + hud_w <= PET_ANCHOR_X - 90.0 {
                        eye_y
                    } else {
                        tucked_y
                    };
                    (hx, hy)
                } else {
                    (local_mon_left, tucked_y)
                }
            }
        }
    } else {
        // Place HUD on preferred side (e.g. when pushing HUD) or opposite bubble/menu side
        let wanted_side = preferred_hud_side.unwrap_or(match side {
            UiSide::Right => UiSide::Left,
            UiSide::Left => UiSide::Right,
        });
        let alt_side = match wanted_side {
            UiSide::Right => UiSide::Left,
            UiSide::Left => UiSide::Right,
        };
        let candidate_x = |s: UiSide| match s {
            UiSide::Left => PET_ANCHOR_X - 72.0 - hud_w,
            UiSide::Right => PET_ANCHOR_X + 72.0,
        };
        let primary_x = candidate_x(wanted_side) + hud_offset[0];
        let hx = if primary_x >= local_mon_left && primary_x + hud_w <= local_mon_right {
            primary_x
        } else {
            (candidate_x(alt_side) + hud_offset[0])
                .clamp(local_mon_left, (local_mon_right - hud_w).max(local_mon_left))
        };
        let max_y = (WINDOW_H as f32 - hud_h - 6.0).max(8.0);
        let min_y = 12.0f32.min(max_y);
        let hy = ((PET_SEAT_Y - hud_h - 10.0) + hud_offset[1]).clamp(min_y, max_y);
        (hx, hy)
    };
    let hud_rect = RectF {
        x: hud_x,
        y: hud_y,
        w: hud_w,
        h: hud_h,
    };

    let (ctx_ring_center, quota_ring_center) =
        hud_ring_centers(hud_rect.x, hud_rect.y, has_ctx, has_quota);

    UiLayoutRects {
        side,
        menu_rect,
        hud_rect,
        ctx_ring_center,
        quota_ring_center,
    }
}

pub fn compute_bubble_rect(
    pet_screen_x: i32,
    mon_left: i32,
    mon_right: i32,
    scale_factor: f32,
    side: UiSide,
    bubble_w: f32,
    bubble_h: f32,
    side_peek: bool,
) -> RectF {
    let sf = scale_factor.max(0.5);
    let win_left_px = pet_screen_x as f32 - PET_ANCHOR_X * sf;
    let local_mon_left = ((mon_left as f32 - win_left_px) / sf + 6.0).max(4.0);
    let local_mon_right = ((mon_right as f32 - win_left_px) / sf - 6.0).min(WINDOW_W as f32 - 4.0);

    let gap_x = if side_peek { 18.0 } else { 38.0 };
    let raw_x = match side {
        UiSide::Right => PET_ANCHOR_X + gap_x,
        UiSide::Left => PET_ANCHOR_X - gap_x - bubble_w,
    };
    let x = raw_x.clamp(local_mon_left, (local_mon_right - bubble_w).max(local_mon_left));
    let y = if side_peek {
        (118.0 - bubble_h).max(6.0)
    } else {
        (162.0 - bubble_h).max(8.0)
    };
    RectF {
        x,
        y,
        w: bubble_w,
        h: bubble_h,
    }
}

#[derive(Debug, Clone)]
pub struct CachedPixmap {
    pub width: u32,
    pub height: u32,
    pub logical_w: f32,
    pub logical_h: f32,
    pub rgba_premul: Vec<u8>,
    pub version: u64,
}

struct BubbleFrameCache {
    full_text: String,
    side: UiSide,
    logical_w: f32,
    logical_h: f32,
    base_pixmap: Pixmap,
    buffer: Buffer,
    pad_left: f32,
    pad_top: f32,
    y_shift: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HudCacheKey {
    lang: Lang,
    privacy_mode: bool,
    has_ctx: bool,
    ctx_known: bool,
    has_quota: bool,
    model_short: String,
    thinking_effort: String,
    live_status_kind: LiveStatusKind,
    live_status_fallback: String,
    total_prompt_tokens: u64,
    total_input_tokens: u64,
    total_output_tokens: u64,
    input_tokens: u64,
    ctx_pct_i32: i32,
    cache_hit_i32: i32,
    session_title: String,
    turn_count: u32,
    tool_calls_count: u32,
    is_running: bool,
    active_sessions: usize,
    today_sessions: usize,
    primary_pct_i32: Option<i32>,
    primary_label: &'static str,
    primary_is_3p: bool,
    secondary_label: &'static str,
    secondary_pct_i32: Option<i32>,
    reset_label: String,
    secondary_reset_label: String,
    five_h_reset_label: String,
    weekly_reset_label: String,
    gemini_5h_i32: Option<i32>,
    gemini_weekly_i32: Option<i32>,
    tp_5h_i32: Option<i32>,
    tp_weekly_i32: Option<i32>,
    expanded: bool,
}

struct LoadedUiSkin {
    bubble_frame: Option<RgbaImage>,
    hud_frame: Option<RgbaImage>,
    menu_frame: Option<RgbaImage>,
    icon_stay: Option<RgbaImage>,
    icon_agy: Option<RgbaImage>,
    icon_hud: Option<RgbaImage>,
    icon_sleep: Option<RgbaImage>,
    badge_effort_frame: Option<RgbaImage>,
    status_working: Option<RgbaImage>,
    status_done: Option<RgbaImage>,
    status_wait: Option<RgbaImage>,
    theme: ResolvedUiTheme,
}

impl LoadedUiSkin {
    fn load(pack: &PackSource, cfg: Option<&UiAssetsConfig>) -> Self {
        let load_opt = |rel: Option<&str>| -> Option<RgbaImage> {
            let r = rel?;
            pack.load_rgba_image(r).ok()
        };
        let prescale = |img: Option<RgbaImage>, px: u32| -> Option<RgbaImage> {
            img.map(|im| {
                if im.width() == px && im.height() == px {
                    im
                } else {
                    imageops::resize(&im, px, px, image::imageops::FilterType::Lanczos3)
                }
            })
        };
        let menu_px = (20.0 * UI_SCALE).round() as u32;
        let status_px = (16.0 * UI_SCALE).round() as u32;
        Self {
            bubble_frame: load_opt(cfg.map(|c| c.bubble_frame.as_str())),
            hud_frame: load_opt(cfg.map(|c| c.hud_frame.as_str())),
            menu_frame: load_opt(cfg.map(|c| c.menu_frame.as_str())),
            icon_stay: prescale(
                load_opt(cfg.and_then(|c| c.icon_stay.as_deref()))
                    .or_else(|| pack.load_rgba_image("ui/icon_stay.png").ok()),
                menu_px,
            ),
            icon_agy: prescale(load_opt(cfg.map(|c| c.icon_agy.as_str())), menu_px),
            icon_hud: prescale(load_opt(cfg.map(|c| c.icon_hud.as_str())), menu_px),
            icon_sleep: prescale(load_opt(cfg.map(|c| c.icon_sleep.as_str())), menu_px),
            badge_effort_frame: load_opt(cfg.and_then(|c| c.badge_effort_frame.as_deref())),
            status_working: prescale(
                load_opt(cfg.and_then(|c| c.status_working.as_deref())),
                status_px,
            ),
            status_done: prescale(
                load_opt(cfg.and_then(|c| c.status_done.as_deref())),
                status_px,
            ),
            status_wait: prescale(
                load_opt(cfg.and_then(|c| c.status_wait.as_deref())),
                status_px,
            ),
            theme: ResolvedUiTheme::from_config(cfg.and_then(|c| c.theme.as_ref())),
        }
    }
}

pub struct OverlayUiRasterizer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    skin: LoadedUiSkin,
    lang: Lang,
    last_bubble_key: (String, usize, UiSide),
    bubble_frame_cache: Option<BubbleFrameCache>,
    bubble_cache: Option<CachedPixmap>,
    last_menu_key: (Option<QuickAction>, bool, HudDisplayMode, bool),
    menu_cache: Option<CachedPixmap>,
    last_hud_key: Option<HudCacheKey>,
    hud_cache: Option<CachedPixmap>,
    last_perch_hint_key: Option<(bool, bool)>,
    perch_hint_cache: Option<CachedPixmap>,
    version_counter: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAlign {
    Left,
    Center,
    Right,
}

impl OverlayUiRasterizer {
    pub fn new_from_source(
        fonts_dir: &Path,
        pack: &PackSource,
        ui_cfg: Option<&UiAssetsConfig>,
        lang: Lang,
    ) -> Self {
        let font_system = build_font_system(fonts_dir);
        let skin = LoadedUiSkin::load(pack, ui_cfg);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            skin,
            lang,
            last_bubble_key: (String::new(), 0, UiSide::Right),
            bubble_frame_cache: None,
            bubble_cache: None,
            last_menu_key: (None, false, HudDisplayMode::Always, false),
            menu_cache: None,
            last_hud_key: None,
            hud_cache: None,
            last_perch_hint_key: None,
            perch_hint_cache: None,
            version_counter: 1,
        }
    }

    pub fn set_lang(&mut self, lang: Lang) {
        if self.lang != lang {
            self.lang = lang;
            self.bubble_frame_cache = None;
            self.bubble_cache = None;
            self.menu_cache = None;
            self.hud_cache = None;
            self.last_hud_key = None;
            self.perch_hint_cache = None;
        }
    }

    pub fn reload_skin(&mut self, pack: &PackSource, ui_cfg: Option<&UiAssetsConfig>) {
        self.skin = LoadedUiSkin::load(pack, ui_cfg);
        self.bubble_frame_cache = None;
        self.bubble_cache = None;
        self.menu_cache = None;
        self.hud_cache = None;
        self.last_hud_key = None;
    }

    pub fn set_theme(&mut self, theme: ResolvedUiTheme) {
        if self.skin.theme != theme {
            self.skin.theme = theme;
            self.bubble_frame_cache = None;
            self.bubble_cache = None;
            self.menu_cache = None;
            self.hud_cache = None;
            self.last_hud_key = None;
            self.perch_hint_cache = None;
        }
    }

    pub fn theme(&self) -> &ResolvedUiTheme {
        &self.skin.theme
    }

    pub fn menu_cell_rect(menu_rect: RectF, col: usize, row: usize) -> RectF {
        let pad = 12.0;
        let gap = 6.0;
        let cell_w = (menu_rect.w - pad * 2.0 - gap) * 0.5;
        let cell_h = (menu_rect.h - pad * 2.0 - gap * 2.0) / 3.0;
        RectF {
            x: menu_rect.x + pad + (col as f32) * (cell_w + gap),
            y: menu_rect.y + pad + (row as f32) * (cell_h + gap),
            w: cell_w.max(0.0),
            h: cell_h.max(0.0),
        }
    }

    pub fn menu_hit_test(menu_rect: RectF, px: f32, py: f32) -> Option<QuickAction> {
        let actions = [
            (0, 0, QuickAction::ToggleStayPut),
            (1, 0, QuickAction::FocusAgy),
            (0, 1, QuickAction::ToggleRings),
            (1, 1, QuickAction::ToggleSleep),
            (0, 2, QuickAction::SaySomething),
            (1, 2, QuickAction::QuitApp),
        ];
        for (col, row, act) in actions {
            if Self::menu_cell_rect(menu_rect, col, row).contains(px, py) {
                return Some(act);
            }
        }
        None
    }

    /// Truncates text cleanly with "…" if it exceeds the bubble's maximum visible line count (4 lines).
    pub fn fit_bubble_text(&mut self, text: &str) -> String {
        let trimmed = text.trim();
        let font_size = 13.8;
        let line_h = 19.5;
        let max_w = 188.0;
        let max_lines = 4usize;

        let count_lines = |fs: &mut FontSystem, s: &str| -> usize {
            let mut buffer = Buffer::new(fs, Metrics::new(font_size * UI_SCALE, line_h * UI_SCALE));
            buffer.set_size(fs, Some(max_w * UI_SCALE), None);
            buffer.set_wrap(fs, Wrap::WordOrGlyph);
            let attrs = Attrs::new().family(Family::SansSerif);
            buffer.set_text(fs, s, attrs, Shaping::Advanced);
            buffer.shape_until_scroll(fs, false);
            buffer.layout_runs().count()
        };

        if count_lines(&mut self.font_system, trimmed) <= max_lines {
            return trimmed.to_string();
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        let mut best = String::from("…");
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let mut cand: String = chars[..mid].iter().collect();
            let cand_trim = cand.trim_end().to_string();
            cand = format!("{cand_trim}…");
            if count_lines(&mut self.font_system, &cand) <= max_lines {
                best = cand;
                lo = mid + 1;
            } else {
                if mid == 0 {
                    break;
                }
                hi = mid - 1;
            }
        }
        best
    }

    pub fn prepare_bubble_typed(&mut self, full_text: &str, visible_text: &str, side: UiSide) {
        let key = (full_text.to_string(), visible_text.len(), side);
        if self.bubble_cache.is_none() || self.last_bubble_key != key {
            self.last_bubble_key = key;
            let (pm, logical_w, logical_h) = self.rasterize_bubble_typed(full_text, visible_text, side);
            self.version_counter += 1;
            self.bubble_cache = Some(CachedPixmap {
                width: pm.width(),
                height: pm.height(),
                logical_w,
                logical_h,
                rgba_premul: pm.data().to_vec(),
                version: self.version_counter,
            });
        }
    }

    pub fn cached_bubble(&self) -> Option<&CachedPixmap> {
        self.bubble_cache.as_ref()
    }

    pub fn prepare_menu(
        &mut self,
        hovered: Option<QuickAction>,
        stay_put: bool,
        hud_mode: HudDisplayMode,
        sleeping: bool,
    ) {
        let key = (hovered, stay_put, hud_mode, sleeping);
        if self.menu_cache.is_none() || self.last_menu_key != key {
            self.last_menu_key = key;
            let (pm, logical_w, logical_h) =
                self.rasterize_menu(hovered, stay_put, hud_mode, sleeping);
            self.version_counter += 1;
            self.menu_cache = Some(CachedPixmap {
                width: pm.width(),
                height: pm.height(),
                logical_w,
                logical_h,
                rgba_premul: pm.data().to_vec(),
                version: self.version_counter,
            });
        }
    }

    pub fn cached_menu(&self) -> Option<&CachedPixmap> {
        self.menu_cache.as_ref()
    }

    pub fn prepare_hud_with_privacy(
        &mut self,
        metrics: &TranscriptMetrics,
        quota: &QuotaStatus,
        expanded: bool,
        privacy_mode: bool,
    ) {
        let show_status = metrics.is_running
            || metrics.live_status_kind != LiveStatusKind::None
            || (!privacy_mode && !metrics.session_title.is_empty());
        if !metrics.has_data && !quota.available && !show_status {
            self.hud_cache = None;
            self.last_hud_key = None;
            return;
        }
        let now_utc = Utc::now();
        let primary = quota.resolve_primary(&metrics.model_family);
        let primary_is_3p = primary.map(|p| p.is_third_party).unwrap_or(false);
        let reset_label = primary
            .map(|p| {
                p.reset_at
                    .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                    .or_else(|| {
                        if !p.is_third_party && p.window_label == "5h" {
                            quota
                                .gemini_5h_reset
                                .as_deref()
                                .map(|s| format_hud_reset_fallback(s, self.lang))
                        } else if !p.is_third_party && p.window_label == "Wk" {
                            quota
                                .gemini_weekly_reset
                                .as_deref()
                                .map(|s| format_hud_reset_fallback(s, self.lang))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let secondary_reset_label = primary
            .map(|p| {
                p.secondary_reset_at
                    .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                    .or_else(|| {
                        if !p.is_third_party && p.secondary_label == "Wk" {
                            quota
                                .gemini_weekly_reset
                                .as_deref()
                                .map(|s| format_hud_reset_fallback(s, self.lang))
                        } else if p.secondary_label == "G5h" {
                            quota
                                .gemini_5h_reset
                                .as_deref()
                                .map(|s| format_hud_reset_fallback(s, self.lang))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let five_h_reset_label = if primary_is_3p {
            quota
                .third_party_5h_reset_at
                .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                .unwrap_or_default()
        } else {
            quota
                .gemini_5h_reset_at
                .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                .or_else(|| {
                    quota
                        .gemini_5h_reset
                        .as_deref()
                        .map(|s| format_hud_reset_fallback(s, self.lang))
                })
                .unwrap_or_default()
        };
        let weekly_reset_label = if primary_is_3p {
            quota
                .third_party_weekly_reset_at
                .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                .unwrap_or_default()
        } else {
            quota
                .gemini_weekly_reset_at
                .map(|dt| format_hud_reset_from(dt, now_utc, self.lang))
                .or_else(|| {
                    quota
                        .gemini_weekly_reset
                        .as_deref()
                        .map(|s| format_hud_reset_fallback(s, self.lang))
                })
                .unwrap_or_default()
        };
        let key = HudCacheKey {
            lang: self.lang,
            privacy_mode,
            has_ctx: metrics.has_data,
            ctx_known: metrics.ctx_known,
            has_quota: quota.available && primary.is_some(),
            model_short: metrics.model_short.clone(),
            thinking_effort: metrics.thinking_effort.clone(),
            live_status_kind: metrics.live_status_kind.clone(),
            live_status_fallback: if privacy_mode {
                if metrics.live_status.is_empty() {
                    String::new()
                } else {
                    "1".into()
                }
            } else {
                metrics.live_status.clone()
            },
            total_prompt_tokens: metrics.total_prompt_tokens,
            total_input_tokens: metrics.total_input_tokens,
            total_output_tokens: metrics.total_output_tokens,
            input_tokens: metrics.input_tokens,
            ctx_pct_i32: (metrics.ctx_pct * 100.0).round() as i32,
            cache_hit_i32: (metrics.cache_hit_pct * 100.0).round() as i32,
            session_title: if privacy_mode {
                String::new()
            } else {
                metrics.session_title.clone()
            },
            turn_count: metrics.turn_count,
            tool_calls_count: metrics.tool_calls_count,
            is_running: metrics.is_running,
            active_sessions: metrics.active_sessions,
            today_sessions: metrics.today_sessions,
            primary_pct_i32: primary.map(|p| (p.pct * 100.0).round() as i32),
            primary_label: primary.map(|p| p.window_label).unwrap_or(""),
            primary_is_3p,
            secondary_label: primary.map(|p| p.secondary_label).unwrap_or(""),
            secondary_pct_i32: primary
                .and_then(|p| p.secondary_pct)
                .map(|v| (v * 100.0).round() as i32),
            reset_label: reset_label.clone(),
            secondary_reset_label: secondary_reset_label.clone(),
            five_h_reset_label: five_h_reset_label.clone(),
            weekly_reset_label: weekly_reset_label.clone(),
            gemini_5h_i32: quota.gemini_5h.map(|v| (v * 100.0).round() as i32),
            gemini_weekly_i32: quota.gemini_weekly.map(|v| (v * 100.0).round() as i32),
            tp_5h_i32: quota.third_party_5h.map(|v| (v * 100.0).round() as i32),
            tp_weekly_i32: quota.third_party_weekly.map(|v| (v * 100.0).round() as i32),
            expanded,
        };
        if self.hud_cache.is_none() || self.last_hud_key.as_ref() != Some(&key) {
            self.last_hud_key = Some(key);
            let (pm, logical_w, logical_h) = self.rasterize_hud(
                metrics,
                quota,
                expanded,
                privacy_mode,
                primary,
                &reset_label,
                &secondary_reset_label,
                &five_h_reset_label,
                &weekly_reset_label,
            );
            self.version_counter += 1;
            self.hud_cache = Some(CachedPixmap {
                width: pm.width(),
                height: pm.height(),
                logical_w,
                logical_h,
                rgba_premul: pm.data().to_vec(),
                version: self.version_counter,
            });
        }
    }

    pub fn cached_hud(&self) -> Option<&CachedPixmap> {
        self.hud_cache.as_ref()
    }

    pub fn prepare_perch_hint_labeled(&mut self, locked: bool, side_peek: bool) {
        let key = (locked, side_peek);
        if self.perch_hint_cache.is_none() || self.last_perch_hint_key != Some(key) {
            self.last_perch_hint_key = Some(key);
            let (pm, logical_w, logical_h) = self.rasterize_perch_hint(locked, side_peek);
            self.version_counter += 1;
            self.perch_hint_cache = Some(CachedPixmap {
                width: pm.width(),
                height: pm.height(),
                logical_w,
                logical_h,
                rgba_premul: pm.data().to_vec(),
                version: self.version_counter,
            });
        }
    }

    pub fn cached_perch_hint(&self) -> Option<&CachedPixmap> {
        self.perch_hint_cache.as_ref()
    }

    fn measure_text(&mut self, text: &str, max_w: f32, font_size: f32, line_h: f32) -> (f32, f32) {
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size * UI_SCALE, line_h * UI_SCALE),
        );
        buffer.set_size(&mut self.font_system, Some(max_w * UI_SCALE), None);
        buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
        let attrs = Attrs::new().family(Family::SansSerif);
        buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut max_line_w = 0.0f32;
        let mut lines = 0u32;
        for run in buffer.layout_runs() {
            max_line_w = max_line_w.max(run.line_w);
            lines += 1;
        }
        let h = (lines.max(1) as f32) * line_h;
        ((max_line_w / UI_SCALE).ceil(), h.ceil())
    }

    fn rasterize_bubble_typed(
        &mut self,
        full_text: &str,
        visible_text: &str,
        side: UiSide,
    ) -> (Pixmap, f32, f32) {
        let needs_rebuild = match &self.bubble_frame_cache {
            Some(c) => c.full_text != full_text || c.side != side,
            None => true,
        };
        if needs_rebuild {
            let font_size = 13.8;
            let line_h = 19.5;
            let pad_left = 20.0;
            let pad_right = 28.0;
            let pad_top = 15.0;
            let (tw, th) = self.measure_text(full_text, 188.0, font_size, line_h);
            let w_log = (tw + pad_left + pad_right).clamp(144.0, 248.0).ceil();
            let body_h_log = (th + pad_top + 14.0).clamp(50.0, 122.0).ceil();
            let h_log = body_h_log + 10.0;

            let pw = (w_log * UI_SCALE).round() as u32;
            let ph = (h_log * UI_SCALE).round() as u32;
            let body_hp = (body_h_log * UI_SCALE).round() as u32;
            let mut base_pm = Pixmap::new(pw, ph).unwrap();

            if let Some(frame) = &self.skin.bubble_frame {
                blit_nine_slice(&mut base_pm, frame, 0, 0, pw, body_hp, 0.34, 0.36, 0.34, 0.34, 0.94);
            } else {
                let mut pb = PathBuilder::new();
                push_round_rect(
                    &mut pb,
                    2.0 * UI_SCALE,
                    2.0 * UI_SCALE,
                    (w_log - 4.0) * UI_SCALE,
                    (body_h_log - 4.0) * UI_SCALE,
                    14.0 * UI_SCALE,
                );
                if let Some(path) = pb.finish() {
                    let mut fill = Paint::default();
                    fill.set_color(Color::from_rgba8(250, 246, 255, 244));
                    fill.anti_alias = true;
                    base_pm.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
                    let mut border = Paint::default();
                    border.set_color(Color::from_rgba8(58, 46, 98, 235));
                    border.anti_alias = true;
                    let mut st = Stroke::default();
                    st.width = 2.0 * UI_SCALE;
                    base_pm.stroke_path(&path, &border, &st, Transform::identity(), None);
                }
            }

            let tail_base_x = match side {
                UiSide::Right => 26.0,
                UiSide::Left => w_log - 26.0,
            };
            let tail_tip_x = match side {
                UiSide::Right => 14.0,
                UiSide::Left => w_log - 14.0,
            };
            let mut tpb = PathBuilder::new();
            tpb.move_to((tail_base_x - 6.0) * UI_SCALE, (body_h_log - 5.0) * UI_SCALE);
            tpb.line_to(tail_tip_x * UI_SCALE, (body_h_log + 7.0) * UI_SCALE);
            tpb.line_to((tail_base_x + 7.0) * UI_SCALE, (body_h_log - 5.0) * UI_SCALE);
            tpb.close();
            if let Some(tp) = tpb.finish() {
                let theme = self.skin.theme;
                let mut fill = Paint::default();
                fill.set_color(ResolvedUiTheme::skia(theme.bubble_tail_fill));
                fill.anti_alias = true;
                base_pm.fill_path(&tp, &fill, FillRule::Winding, Transform::identity(), None);
                let mut stroke_p = Paint::default();
                stroke_p.set_color(ResolvedUiTheme::skia(theme.bubble_tail_border));
                stroke_p.anti_alias = true;
                let mut st = Stroke::default();
                st.width = 1.6 * UI_SCALE;
                base_pm.stroke_path(&tp, &stroke_p, &st, Transform::identity(), None);
            }

            let box_w = w_log - pad_left - pad_right;
            let box_h = body_h_log - pad_top - 10.0;
            let sx = pad_left * UI_SCALE;
            let sy = pad_top * UI_SCALE;
            let sw = box_w * UI_SCALE;
            let sh = box_h * UI_SCALE;
            let fs = font_size * UI_SCALE;
            let lh = line_h * UI_SCALE;

            let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(fs, lh));
            buffer.set_size(&mut self.font_system, Some(sw), Some(sh));
            buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
            let attrs = Attrs::new().family(Family::SansSerif);
            buffer.set_text(&mut self.font_system, full_text, attrs, Shaping::Advanced);
            buffer.shape_until_scroll(&mut self.font_system, false);

            let line_count = buffer.layout_runs().count().max(1);
            let total_h = (line_count as f32) * lh;
            let mut min_py = i32::MAX;
            let mut max_py = i32::MIN;
            let dummy_col = CtColor::rgba(255, 255, 255, 255);
            for run in buffer.layout_runs() {
                let base_y = run.line_y.round() as i32;
                for glyph in run.glyphs.iter() {
                    let physical = glyph.physical((sx, sy), 1.0);
                    self.swash_cache.with_pixels(
                        &mut self.font_system,
                        physical.cache_key,
                        dummy_col,
                        |_gx, gy, c| {
                            if c.a() >= 24 {
                                let py = base_y + physical.y + gy;
                                min_py = min_py.min(py);
                                max_py = max_py.max(py);
                            }
                        },
                    );
                }
            }
            let y_shift = if min_py <= max_py {
                let ink_mid = (min_py as f32 + max_py as f32) * 0.5;
                sy + sh * 0.5 - ink_mid
            } else {
                ((sh - total_h) * 0.5).max(0.0)
            };

            self.bubble_frame_cache = Some(BubbleFrameCache {
                full_text: full_text.to_string(),
                side,
                logical_w: w_log,
                logical_h: h_log,
                base_pixmap: base_pm,
                buffer,
                pad_left,
                pad_top,
                y_shift,
            });
        }

        let cache = self.bubble_frame_cache.as_ref().unwrap();
        let mut pm = cache.base_pixmap.clone();
        let visible_byte_len = visible_text.len();
        let bubble_text_col = ResolvedUiTheme::ct(self.skin.theme.bubble_text);
        let sx = cache.pad_left * UI_SCALE;
        let sy = cache.pad_top * UI_SCALE;
        let pw = pm.width() as i32;
        let ph = pm.height() as i32;
        let data = pm.data_mut();
        for run in cache.buffer.layout_runs() {
            for glyph in run.glyphs.iter() {
                if glyph.start >= visible_byte_len {
                    continue;
                }
                let physical = glyph.physical((sx, sy + cache.y_shift), 1.0);
                self.swash_cache.with_pixels(
                    &mut self.font_system,
                    physical.cache_key,
                    bubble_text_col,
                    |gx, gy, c| {
                        let px = physical.x + gx;
                        let py = run.line_y.round() as i32 + physical.y + gy;
                        if px < 0 || py < 0 || px >= pw || py >= ph {
                            return;
                        }
                        let sa = c.a() as f32 / 255.0;
                        if sa <= 0.001 {
                            return;
                        }
                        let idx = ((py * pw + px) * 4) as usize;
                        let sr = c.r() as f32 * sa;
                        let sg = c.g() as f32 * sa;
                        let sb = c.b() as f32 * sa;
                        let inv = 1.0 - sa;
                        data[idx] = (sr + data[idx] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 1] =
                            (sg + data[idx + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 2] =
                            (sb + data[idx + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 3] =
                            (sa * 255.0 + data[idx + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                    },
                );
            }
        }
        (pm, cache.logical_w, cache.logical_h)
    }

    fn rasterize_menu(
        &mut self,
        hovered: Option<QuickAction>,
        stay_put: bool,
        hud_mode: HudDisplayMode,
        sleeping: bool,
    ) -> (Pixmap, f32, f32) {
        let w_log = 164.0f32;
        let h_log = 172.0f32;
        let pw = (w_log * UI_SCALE).round() as u32;
        let ph = (h_log * UI_SCALE).round() as u32;
        let mut pm = Pixmap::new(pw, ph).unwrap();

        if let Some(frame) = &self.skin.menu_frame {
            blit_nine_slice(&mut pm, frame, 0, 0, pw, ph, 0.22, 0.24, 0.22, 0.24, 0.86);
        } else {
            let mut pb = PathBuilder::new();
            push_round_rect(
                &mut pb,
                UI_SCALE,
                UI_SCALE,
                (w_log - 2.0) * UI_SCALE,
                (h_log - 2.0) * UI_SCALE,
                12.0 * UI_SCALE,
            );
            if let Some(path) = pb.finish() {
                let mut fill = Paint::default();
                fill.set_color(Color::from_rgba8(28, 22, 54, 238));
                fill.anti_alias = true;
                pm.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
            }
        }

        let icons = [
            (
                QuickAction::ToggleStayPut,
                0,
                0,
                i18n::menu_stay_put(stay_put, self.lang),
                stay_put,
            ),
            (
                QuickAction::FocusAgy,
                1,
                0,
                i18n::menu_focus_agy(self.lang),
                false,
            ),
            (
                QuickAction::ToggleRings,
                0,
                1,
                i18n::menu_toggle_hud(hud_mode, self.lang),
                hud_mode != HudDisplayMode::Hidden,
            ),
            (
                QuickAction::ToggleSleep,
                1,
                1,
                i18n::menu_toggle_sleep(sleeping, self.lang),
                false,
            ),
            (
                QuickAction::SaySomething,
                0,
                2,
                i18n::menu_say_something(self.lang),
                false,
            ),
            (
                QuickAction::QuitApp,
                1,
                2,
                i18n::menu_quit_bye(self.lang),
                false,
            ),
        ];

        let menu_bounds = RectF {
            x: 0.0,
            y: 0.0,
            w: w_log,
            h: h_log,
        };
        let theme = self.skin.theme;
        for (action, col, row, label, is_active) in icons {
            let icon_img = match action {
                QuickAction::ToggleStayPut => self.skin.icon_stay.as_ref(),
                QuickAction::FocusAgy => self.skin.icon_agy.as_ref(),
                QuickAction::ToggleRings => self.skin.icon_hud.as_ref(),
                QuickAction::ToggleSleep => self.skin.icon_sleep.as_ref(),
                QuickAction::SaySomething | QuickAction::QuitApp => None,
            };
            let cell = Self::menu_cell_rect(menu_bounds, col, row);
            let x = cell.x;
            let y = cell.y;
            let cell_w = cell.w;
            let cell_h = cell.h;
            let is_hov = hovered == Some(action);

            let mut cpb = PathBuilder::new();
            push_round_rect(
                &mut cpb,
                x * UI_SCALE,
                y * UI_SCALE,
                cell_w * UI_SCALE,
                cell_h * UI_SCALE,
                8.0 * UI_SCALE,
            );
            if let Some(cp) = cpb.finish() {
                let mut fill = Paint::default();
                let base_fill = match (is_hov, is_active) {
                    (true, true) => {
                        let [r, g, b, a] = theme.menu_tile_hover;
                        Color::from_rgba8(r.saturating_add(16), g.saturating_add(10), b, a.saturating_add(8))
                    }
                    (true, false) => ResolvedUiTheme::skia(theme.menu_tile_hover),
                    (false, true) => ResolvedUiTheme::skia(theme.menu_tile_active),
                    (false, false) => ResolvedUiTheme::skia(theme.menu_tile_bg),
                };
                fill.set_color(base_fill);
                fill.anti_alias = true;
                pm.fill_path(&cp, &fill, FillRule::Winding, Transform::identity(), None);

                if is_hov || is_active {
                    let mut border = Paint::default();
                    let ba = if is_hov {
                        theme.accent_border[3]
                    } else {
                        ((theme.accent_border[3] as u16 * 8) / 10) as u8
                    };
                    border.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, ba));
                    border.anti_alias = true;
                    let mut st = Stroke::default();
                    st.width = (if is_hov { 1.4 } else { 1.15 }) * UI_SCALE;
                    pm.stroke_path(&cp, &border, &st, Transform::identity(), None);
                }
            }

            if let Some(icon) = icon_img {
                blit_straight_rgba_onto_pixmap(
                    &mut pm,
                    icon,
                    ((x + (cell_w - 20.0) * 0.5) * UI_SCALE).round() as i32,
                    ((y + 3.0) * UI_SCALE).round() as i32,
                );
            } else if action == QuickAction::ToggleStayPut {
                draw_pin_fallback_icon(
                    &mut pm,
                    (x + cell_w * 0.5) * UI_SCALE,
                    (y + 13.0) * UI_SCALE,
                    UI_SCALE,
                    is_active,
                    &theme,
                );
            } else if action == QuickAction::SaySomething {
                let cx = (x + cell_w * 0.5) * UI_SCALE;
                let cy = (y + 12.0) * UI_SCALE;
                let mut bpb = PathBuilder::new();
                push_round_rect(
                    &mut bpb,
                    cx - 7.5 * UI_SCALE,
                    cy - 5.5 * UI_SCALE,
                    15.0 * UI_SCALE,
                    10.5 * UI_SCALE,
                    4.2 * UI_SCALE,
                );
                if let Some(bp) = bpb.finish() {
                    let mut fill = Paint::default();
                    fill.set_color(ResolvedUiTheme::skia_alpha(theme.hud_ctx_accent, 220));
                    fill.anti_alias = true;
                    pm.fill_path(&bp, &fill, FillRule::Winding, Transform::identity(), None);
                    let mut st_paint = Paint::default();
                    st_paint.set_color(ResolvedUiTheme::skia(theme.accent_border));
                    st_paint.anti_alias = true;
                    let mut st = Stroke::default();
                    st.width = 1.2 * UI_SCALE;
                    pm.stroke_path(&bp, &st_paint, &st, Transform::identity(), None);
                }
                let mut tpb = PathBuilder::new();
                tpb.move_to(cx - 3.0 * UI_SCALE, cy + 4.8 * UI_SCALE);
                tpb.line_to(cx - 4.8 * UI_SCALE, cy + 8.0 * UI_SCALE);
                tpb.line_to(cx + 0.6 * UI_SCALE, cy + 4.8 * UI_SCALE);
                if let Some(tp) = tpb.finish() {
                    let mut fill = Paint::default();
                    fill.set_color(ResolvedUiTheme::skia_alpha(theme.hud_ctx_accent, 220));
                    fill.anti_alias = true;
                    pm.fill_path(&tp, &fill, FillRule::Winding, Transform::identity(), None);
                }
            } else if action == QuickAction::QuitApp {
                let cx = (x + cell_w * 0.5) * UI_SCALE;
                let cy = (y + 13.0) * UI_SCALE;
                let r = 6.5 * UI_SCALE;
                let mut xpb = PathBuilder::new();
                xpb.move_to(cx - r, cy - r);
                xpb.line_to(cx + r, cy + r);
                xpb.move_to(cx + r, cy - r);
                xpb.line_to(cx - r, cy + r);
                if let Some(xp) = xpb.finish() {
                    let mut p = Paint::default();
                    p.set_color(Color::from_rgba8(244, 152, 178, 240));
                    p.anti_alias = true;
                    let mut st = Stroke::default();
                    st.width = 2.0 * UI_SCALE;
                    st.line_cap = tiny_skia::LineCap::Round;
                    pm.stroke_path(&xp, &p, &st, Transform::identity(), None);
                }
            }

            self.draw_text_box(
                &mut pm,
                label,
                x + 2.0,
                y + 24.0,
                cell_w - 4.0,
                17.0,
                11.2,
                13.5,
                ResolvedUiTheme::ct(theme.menu_text),
                true,
                true,
                true,
            );
        }

        (pm, w_log, h_log)
    }

    fn rasterize_hud(
        &mut self,
        metrics: &TranscriptMetrics,
        quota: &QuotaStatus,
        expanded: bool,
        privacy_mode: bool,
        primary: Option<crate::telemetry::quota::PrimaryQuota>,
        reset_label: &str,
        secondary_reset_label: &str,
        five_h_reset_label: &str,
        weekly_reset_label: &str,
    ) -> (Pixmap, f32, f32) {
        let has_ctx = metrics.has_data;
        let has_q = quota.available && primary.is_some();
        let footer_text = build_hud_footer_with_privacy(metrics, self.lang, privacy_mode);
        let has_footer = !footer_text.is_empty();

        let format_k = |tokens: u64| -> u64 {
            if tokens >= 1000 {
                (tokens + 500) / 1000
            } else if tokens > 0 {
                1
            } else {
                0
            }
        };

        let mut detail_rows: Vec<(String, String)> = Vec::new();
        if expanded {
            if has_ctx {
                detail_rows.push((
                    i18n::hud_detail_tools_label(self.lang).into(),
                    i18n::hud_detail_tools_value(metrics.tool_calls_count, self.lang),
                ));
                let in_k = format_k(metrics.total_input_tokens.max(metrics.input_tokens));
                let out_k = format_k(metrics.total_output_tokens);
                detail_rows.push((
                    i18n::hud_detail_io_label(self.lang).into(),
                    format!("{in_k}K / {out_k}K"),
                ));
            }
            if has_q {
                if !five_h_reset_label.is_empty() {
                    detail_rows.push((
                        i18n::hud_detail_5h_reset_label(self.lang).into(),
                        five_h_reset_label.to_string(),
                    ));
                }
                if !weekly_reset_label.is_empty() {
                    detail_rows.push((
                        i18n::hud_detail_weekly_reset_label(self.lang).into(),
                        weekly_reset_label.to_string(),
                    ));
                }
            }
            let primary_is_3p = primary.map(|p| p.is_third_party).unwrap_or(false);
            if primary_is_3p && (quota.gemini_5h.is_some() || quota.gemini_weekly.is_some()) {
                let g5 = quota
                    .gemini_5h
                    .map(|v| format!("{}%", (v * 100.0).round() as i32))
                    .unwrap_or_else(|| "—".into());
                let gw = quota
                    .gemini_weekly
                    .map(|v| format!("{}%", (v * 100.0).round() as i32))
                    .unwrap_or_else(|| "—".into());
                detail_rows.push(("Gemini 5h/Wk".into(), format!("{g5} / {gw}")));
            } else if !primary_is_3p
                && (quota.third_party_5h.is_some() || quota.third_party_weekly.is_some())
            {
                let p5 = quota
                    .third_party_5h
                    .map(|v| format!("{}%", (v * 100.0).round() as i32))
                    .unwrap_or_else(|| "—".into());
                let pw = quota
                    .third_party_weekly
                    .map(|v| format!("{}%", (v * 100.0).round() as i32))
                    .unwrap_or_else(|| "—".into());
                detail_rows.push((
                    i18n::hud_detail_3p_label(self.lang).into(),
                    format!("{p5} / {pw}"),
                ));
            } else if metrics.today_sessions > 0 {
                detail_rows.push((
                    i18n::hud_detail_sessions_label(self.lang).into(),
                    format!("{} / {}", metrics.active_sessions, metrics.today_sessions),
                ));
            }
        }

        let theme = self.skin.theme;
        let rows = u32::from(has_ctx) + u32::from(has_q);
        let w_log = HUD_W;
        let h_log = (HUD_ROW_TOP
            + (rows as f32) * HUD_ROW_STRIDE
            + if has_footer { 22.0 } else { 0.0 }
            + if expanded && !detail_rows.is_empty() {
                5.5 + (detail_rows.len() as f32) * 16.5 + 8.0
            } else {
                9.0
            })
        .max(86.0);
        let pw = (w_log * UI_SCALE).round() as u32;
        let ph = (h_log * UI_SCALE).round() as u32;

        let mut pm = Pixmap::new(pw, ph).unwrap();

        if let Some(frame) = &self.skin.hud_frame {
            blit_nine_slice(&mut pm, frame, 0, 0, pw, ph, 0.22, 0.24, 0.22, 0.24, 0.80);
        } else {
            let mut pb = PathBuilder::new();
            push_round_rect(
                &mut pb,
                UI_SCALE,
                UI_SCALE,
                (w_log - 2.0) * UI_SCALE,
                (h_log - 2.0) * UI_SCALE,
                10.0 * UI_SCALE,
            );
            if let Some(path) = pb.finish() {
                let mut fill = Paint::default();
                fill.set_color(Color::from_rgba8(22, 18, 46, 204));
                fill.anti_alias = true;
                pm.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
            }
        }

        // Top header: state emblem + model name + effort plaque
        let status_icon = if metrics.live_status_kind == LiveStatusKind::WaitingInput
            || metrics.live_status_kind.is_error()
            || matches!(metrics.live_status.as_str(), "等待确认" | "步骤出错" | "命令报错")
        {
            self.skin.status_wait.as_ref().or(self.skin.status_working.as_ref())
        } else if metrics.is_running {
            self.skin.status_working.as_ref()
        } else {
            self.skin.status_done.as_ref().or(self.skin.icon_agy.as_ref())
        };
        if let Some(ico) = status_icon {
            blit_straight_rgba_onto_pixmap(
                &mut pm,
                ico,
                (13.5 * UI_SCALE).round() as i32,
                (7.0 * UI_SCALE).round() as i32,
            );
        } else {
            let cx = 21.0 * UI_SCALE;
            let cy = 15.0 * UI_SCALE;
            let r = 4.5 * UI_SCALE;
            let mut dpb = PathBuilder::new();
            dpb.move_to(cx, cy - r);
            dpb.line_to(cx + r * 0.85, cy);
            dpb.line_to(cx, cy + r);
            dpb.line_to(cx - r * 0.85, cy);
            dpb.close();
            if let Some(dp) = dpb.finish() {
                let mut fill = Paint::default();
                fill.set_color(if metrics.is_running {
                    ResolvedUiTheme::skia(theme.hud_status_active)
                } else {
                    ResolvedUiTheme::skia(theme.hud_title)
                });
                fill.anti_alias = true;
                pm.fill_path(&dp, &fill, FillRule::Winding, Transform::identity(), None);
            }
        }

        let model_part = if !metrics.model_short.is_empty() {
            metrics.model_short.as_str()
        } else {
            "Antigravity"
        };
        let model_x = 32.5;

        let right_badge = if !metrics.thinking_effort.is_empty() {
            i18n::localize_effort(&metrics.thinking_effort, self.lang)
        } else if metrics.active_sessions > 1 {
            i18n::hud_active_sessions_badge(metrics.active_sessions, self.lang)
        } else {
            String::new()
        };

        let mut model_max_w = 172.0 - model_x;
        if !right_badge.is_empty() {
            let (bw, _) = self.measure_text(&right_badge, 58.0, 10.0, 13.0);
            let badge_w = (bw + 16.0).clamp(34.0, 56.0);
            let badge_h = 18.5;
            let badge_x = 172.0 - badge_w;
            let badge_y = 5.75;
            model_max_w = (badge_x - model_x - 4.0).max(58.0);

            if let Some(frame) = &self.skin.badge_effort_frame {
                blit_nine_slice(
                    &mut pm,
                    frame,
                    (badge_x * UI_SCALE).round() as u32,
                    (badge_y * UI_SCALE).round() as u32,
                    (badge_w * UI_SCALE).round() as u32,
                    (badge_h * UI_SCALE).round() as u32,
                    0.14,
                    0.18,
                    0.14,
                    0.18,
                    0.96,
                );
            } else {
                let mut pp = PathBuilder::new();
                push_round_rect(
                    &mut pp,
                    badge_x * UI_SCALE,
                    badge_y * UI_SCALE,
                    badge_w * UI_SCALE,
                    badge_h * UI_SCALE,
                    3.0 * UI_SCALE,
                );
                if let Some(path) = pp.finish() {
                    let mut fill = Paint::default();
                    fill.set_color(ResolvedUiTheme::skia(theme.menu_tile_bg));
                    fill.anti_alias = true;
                    pm.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

                    let mut border = Paint::default();
                    border.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, 195));
                    border.anti_alias = true;
                    let mut st = Stroke::default();
                    st.width = 0.9 * UI_SCALE;
                    pm.stroke_path(&path, &border, &st, Transform::identity(), None);
                }
            }

            self.draw_text_aligned(
                &mut pm,
                &right_badge,
                badge_x + 1.0,
                badge_y,
                badge_w - 2.0,
                badge_h,
                10.0,
                13.0,
                ResolvedUiTheme::ct(theme.hud_title),
                TextAlign::Center,
                true,
                true,
            );
        }

        let model_display = self.fit_single_line_text(model_part, model_max_w, 12.4, 15.5);
        self.draw_text_aligned(
            &mut pm,
            &model_display,
            model_x,
            6.5,
            model_max_w,
            17.0,
            12.4,
            15.5,
            ResolvedUiTheme::ct(theme.hud_title),
            TextAlign::Left,
            true,
            true,
        );

        // Accent hairline separating header from KPI rows
        let mut hpb = PathBuilder::new();
        if let Some(rect) = tiny_skia::Rect::from_xywh(
            14.0 * UI_SCALE,
            27.5 * UI_SCALE,
            158.0 * UI_SCALE,
            0.9 * UI_SCALE,
        ) {
            hpb.push_rect(rect);
            if let Some(p) = hpb.finish() {
                let mut hp = Paint::default();
                hp.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, 110));
                pm.fill_path(&p, &hp, FillRule::Winding, Transform::identity(), None);
            }
        }

        let mut cur_y = HUD_ROW_TOP;
        if has_ctx {
            let ctx_pct = (metrics.ctx_pct * 100.0).round() as i32;
            let cache_pct = (metrics.cache_hit_pct * 100.0).round() as i32;
            let total_k = metrics.total_prompt_tokens / 1000;
            let pct_font = if metrics.ctx_known && ctx_pct >= 100 { 8.8 } else { 10.6 };
            let ctx_ring_text = if metrics.ctx_known {
                format!("{ctx_pct}%")
            } else {
                "—".to_string()
            };

            self.draw_text_aligned(
                &mut pm,
                &ctx_ring_text,
                HUD_RING_X - HUD_RING_R,
                cur_y + HUD_RING_CENTER_Y_OFFSET - HUD_RING_R,
                HUD_RING_R * 2.0,
                HUD_RING_R * 2.0,
                pct_font,
                13.5,
                ResolvedUiTheme::ct(theme.hud_primary),
                TextAlign::Center,
                true,
                true,
            );

            self.draw_text_aligned(
                &mut pm,
                &format!("{total_k}K"),
                59.0,
                cur_y + 1.5,
                80.0,
                20.0,
                14.6,
                17.5,
                ResolvedUiTheme::ct(theme.hud_primary),
                TextAlign::Left,
                true,
                true,
            );
            self.draw_text_aligned(
                &mut pm,
                "CTX",
                140.0,
                cur_y + 3.5,
                32.0,
                16.0,
                10.2,
                13.0,
                ResolvedUiTheme::ct(theme.hud_ctx_accent),
                TextAlign::Right,
                true,
                true,
            );
            self.draw_text_aligned(
                &mut pm,
                &format!("Cache {cache_pct}%"),
                59.0,
                cur_y + 22.5,
                113.0,
                16.0,
                10.6,
                13.5,
                ResolvedUiTheme::ct(theme.hud_ctx_accent),
                TextAlign::Left,
                true,
                true,
            );

            if has_q {
                let mut spb = PathBuilder::new();
                if let Some(rect) = tiny_skia::Rect::from_xywh(
                    59.0 * UI_SCALE,
                    (cur_y + 40.5) * UI_SCALE,
                    113.0 * UI_SCALE,
                    0.7 * UI_SCALE,
                ) {
                    spb.push_rect(rect);
                    if let Some(p) = spb.finish() {
                        let mut sp = Paint::default();
                        sp.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, 42));
                        pm.fill_path(&p, &sp, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
            cur_y += HUD_ROW_STRIDE;
        }

        if has_q {
            let p = primary.unwrap();
            let q_pct = (p.pct * 100.0).round() as i32;
            let sub_pct = p.secondary_pct.map(|v| (v * 100.0).round() as i32);
            let pct_font = if q_pct >= 100 { 8.8 } else { 10.6 };
            let q_pct_col = if q_pct <= 20 {
                ResolvedUiTheme::ct(theme.ring_crit)
            } else {
                ResolvedUiTheme::ct(theme.hud_primary)
            };

            self.draw_text_aligned(
                &mut pm,
                &format!("{q_pct}%"),
                HUD_RING_X - HUD_RING_R,
                cur_y + HUD_RING_CENTER_Y_OFFSET - HUD_RING_R,
                HUD_RING_R * 2.0,
                HUD_RING_R * 2.0,
                pct_font,
                13.5,
                q_pct_col,
                TextAlign::Center,
                true,
                true,
            );

            let hero_q = if reset_label.is_empty() {
                i18n::hero_5h_fallback(self.lang)
            } else {
                reset_label
            };
            let sub_weekly = i18n::hud_secondary_quota_label(p.secondary_label, sub_pct, self.lang);
            let sub_col = if sub_pct.is_some_and(|w_pct| w_pct <= 25) {
                ResolvedUiTheme::ct(theme.ring_warn)
            } else {
                ResolvedUiTheme::ct(theme.hud_secondary)
            };

            self.draw_text_aligned(
                &mut pm,
                hero_q,
                59.0,
                cur_y + 1.5,
                84.0,
                20.0,
                13.0,
                17.5,
                ResolvedUiTheme::ct(theme.hud_primary),
                TextAlign::Left,
                true,
                true,
            );
            self.draw_text_aligned(
                &mut pm,
                p.window_label,
                144.0,
                cur_y + 3.5,
                28.0,
                16.0,
                10.2,
                13.0,
                ResolvedUiTheme::ct(theme.hud_quota_accent),
                TextAlign::Right,
                true,
                true,
            );
            if !p.secondary_label.is_empty() || p.secondary_pct.is_some() {
                if !secondary_reset_label.is_empty() {
                    self.draw_text_aligned(
                        &mut pm,
                        &sub_weekly,
                        59.0,
                        cur_y + 22.5,
                        55.0,
                        16.0,
                        10.4,
                        13.5,
                        sub_col,
                        TextAlign::Left,
                        true,
                        true,
                    );
                    self.draw_text_aligned(
                        &mut pm,
                        secondary_reset_label,
                        115.0,
                        cur_y + 22.5,
                        57.0,
                        16.0,
                        9.6,
                        13.5,
                        ResolvedUiTheme::ct(theme.hud_secondary),
                        TextAlign::Right,
                        true,
                        true,
                    );
                } else {
                    self.draw_text_aligned(
                        &mut pm,
                        &sub_weekly,
                        59.0,
                        cur_y + 22.5,
                        113.0,
                        16.0,
                        10.6,
                        13.5,
                        sub_col,
                        TextAlign::Left,
                        true,
                        true,
                    );
                }
            }
            cur_y += HUD_ROW_STRIDE;
        }

        if has_footer {
            let mut fpb = PathBuilder::new();
            if let Some(rect) = tiny_skia::Rect::from_xywh(
                14.0 * UI_SCALE,
                (cur_y + 0.5) * UI_SCALE,
                158.0 * UI_SCALE,
                0.7 * UI_SCALE,
            ) {
                fpb.push_rect(rect);
                if let Some(p) = fpb.finish() {
                    let mut fp = Paint::default();
                    fp.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, 68));
                    pm.fill_path(&p, &fp, FillRule::Winding, Transform::identity(), None);
                }
            }
            let has_active_status = (metrics.is_running || metrics.live_status_kind.is_error())
                && (metrics.live_status_kind != LiveStatusKind::None
                    || !metrics.live_status.is_empty());
            let color = if metrics.live_status_kind.is_error() {
                ResolvedUiTheme::ct(theme.ring_crit)
            } else if has_active_status {
                ResolvedUiTheme::ct(theme.hud_status_active)
            } else {
                ResolvedUiTheme::ct(theme.hud_secondary)
            };
            self.draw_text_aligned(
                &mut pm,
                &footer_text,
                14.0,
                cur_y + 3.5,
                158.0,
                17.0,
                10.6,
                14.0,
                color,
                TextAlign::Center,
                true,
                true,
            );
            cur_y += 22.0;
        }

        if expanded && !detail_rows.is_empty() {
            let mut epb = PathBuilder::new();
            if let Some(rect) = tiny_skia::Rect::from_xywh(
                14.0 * UI_SCALE,
                (cur_y + 1.5) * UI_SCALE,
                158.0 * UI_SCALE,
                0.7 * UI_SCALE,
            ) {
                epb.push_rect(rect);
                if let Some(p) = epb.finish() {
                    let mut hp = Paint::default();
                    hp.set_color(ResolvedUiTheme::skia_alpha(theme.accent_border, 68));
                    pm.fill_path(&p, &hp, FillRule::Winding, Transform::identity(), None);
                }
            }
            cur_y += 5.5;
            for (k, v) in detail_rows {
                self.draw_text_aligned(
                    &mut pm,
                    &k,
                    14.0,
                    cur_y,
                    82.0,
                    16.0,
                    10.0,
                    13.0,
                    ResolvedUiTheme::ct(theme.hud_secondary),
                    TextAlign::Left,
                    true,
                    true,
                );
                self.draw_text_aligned(
                    &mut pm,
                    &v,
                    90.0,
                    cur_y,
                    82.0,
                    16.0,
                    10.0,
                    13.0,
                    ResolvedUiTheme::ct(theme.hud_primary),
                    TextAlign::Right,
                    true,
                    true,
                );
                cur_y += 16.5;
            }
        }

        (pm, w_log, h_log)
    }

    fn rasterize_perch_hint(&mut self, locked: bool, side_peek: bool) -> (Pixmap, f32, f32) {
        let w_log = 144.0f32;
        let h_log = 44.0f32;
        let pw = (w_log * UI_SCALE).round() as u32;
        let ph = (h_log * UI_SCALE).round() as u32;
        let mut pm = Pixmap::new(pw, ph).unwrap();

        let bar_y = 18.0f32;
        // Soft aura behind window-edge bar
        let mut gpb = PathBuilder::new();
        push_round_rect(
            &mut gpb,
            10.0 * UI_SCALE,
            (bar_y - 4.0) * UI_SCALE,
            124.0 * UI_SCALE,
            8.0 * UI_SCALE,
            4.0 * UI_SCALE,
        );
        if let Some(gp) = gpb.finish() {
            let mut paint = Paint::default();
            paint.set_color(if locked {
                Color::from_rgba8(120, 245, 200, 82)
            } else {
                Color::from_rgba8(116, 198, 255, 52)
            });
            paint.anti_alias = true;
            pm.fill_path(&gp, &paint, FillRule::Winding, Transform::identity(), None);
        }

        // Sharp landing energy line at exact window top contact y = 18.0
        let mut lpb = PathBuilder::new();
        push_round_rect(
            &mut lpb,
            14.0 * UI_SCALE,
            (bar_y - 1.5) * UI_SCALE,
            116.0 * UI_SCALE,
            3.0 * UI_SCALE,
            1.5 * UI_SCALE,
        );
        if let Some(lp) = lpb.finish() {
            let mut paint = Paint::default();
            paint.set_color(if locked {
                Color::from_rgba8(152, 255, 212, 245)
            } else {
                Color::from_rgba8(142, 218, 255, 210)
            });
            paint.anti_alias = true;
            pm.fill_path(&lp, &paint, FillRule::Winding, Transform::identity(), None);
        }

        // Tiny diamond anchors at left/right ends + center notch
        for dx in [14.0f32, 130.0] {
            let mut dpb = PathBuilder::new();
            let r = 3.5;
            dpb.move_to(dx * UI_SCALE, (bar_y - r) * UI_SCALE);
            dpb.line_to((dx + r) * UI_SCALE, bar_y * UI_SCALE);
            dpb.line_to(dx * UI_SCALE, (bar_y + r) * UI_SCALE);
            dpb.line_to((dx - r) * UI_SCALE, bar_y * UI_SCALE);
            dpb.close();
            if let Some(dp) = dpb.finish() {
                let mut paint = Paint::default();
                paint.set_color(if locked {
                    Color::from_rgba8(248, 224, 152, 245)
                } else {
                    Color::from_rgba8(178, 232, 255, 220)
                });
                paint.anti_alias = true;
                pm.fill_path(&dp, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }

        let label = if side_peek {
            i18n::side_peek_hint_label(locked, self.lang)
        } else {
            i18n::perch_hint_label(locked, self.lang)
        };
        let pill_w = match (self.lang, locked, side_peek) {
            (Lang::Zh, true, false) => 66.0,
            (Lang::Zh, true, true) => 86.0,
            (Lang::Zh, false, _) => 96.0,
            (Lang::En, _, _) => 96.0,
        };
        let pill_h = 17.0;
        let pill_x = (w_log - pill_w) * 0.5;
        let pill_y = bar_y + 5.5;

        let mut ppb = PathBuilder::new();
        push_round_rect(
            &mut ppb,
            pill_x * UI_SCALE,
            pill_y * UI_SCALE,
            pill_w * UI_SCALE,
            pill_h * UI_SCALE,
            (pill_h * 0.5) * UI_SCALE,
        );
        if let Some(pp) = ppb.finish() {
            let mut fill = Paint::default();
            fill.set_color(if locked {
                Color::from_rgba8(26, 44, 58, 224)
            } else {
                Color::from_rgba8(24, 24, 52, 212)
            });
            fill.anti_alias = true;
            pm.fill_path(&pp, &fill, FillRule::Winding, Transform::identity(), None);

            let mut border = Paint::default();
            border.set_color(if locked {
                Color::from_rgba8(144, 248, 206, 235)
            } else {
                Color::from_rgba8(126, 204, 255, 195)
            });
            border.anti_alias = true;
            let mut st = Stroke::default();
            st.width = 1.1 * UI_SCALE;
            pm.stroke_path(&pp, &border, &st, Transform::identity(), None);
        }

        self.draw_text_aligned(
            &mut pm,
            label,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            9.6,
            13.0,
            if locked {
                CtColor::rgb(176, 255, 222)
            } else {
                CtColor::rgb(204, 234, 255)
            },
            TextAlign::Center,
            true,
            true,
        );

        (pm, w_log, h_log)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_box(
        &mut self,
        pm: &mut Pixmap,
        text: &str,
        ox: f32,
        oy: f32,
        box_w: f32,
        box_h: f32,
        font_size: f32,
        line_height: f32,
        color: CtColor,
        center: bool,
        v_center: bool,
        shadow: bool,
    ) {
        self.draw_text_aligned(
            pm,
            text,
            ox,
            oy,
            box_w,
            box_h,
            font_size,
            line_height,
            color,
            if center { TextAlign::Center } else { TextAlign::Left },
            v_center,
            shadow,
        );
    }

    fn fit_single_line_text(&mut self, text: &str, max_w: f32, font_size: f32, line_h: f32) -> String {
        let single = text.replace(['\r', '\n'], " ");
        let trimmed = single.trim();
        if trimmed.is_empty() || max_w <= 0.0 {
            return String::new();
        }
        if self.measure_text(trimmed, max_w * 4.0, font_size, line_h).0 <= max_w {
            return trimmed.to_string();
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        let mut best = String::from("…");
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let stem: String = chars[..mid].iter().collect();
            let cand = format!("{}…", stem.trim_end_matches(|c: char| matches!(c, '-' | '_' | ' ' | '\t')));
            if self.measure_text(&cand, max_w * 4.0, font_size, line_h).0 <= max_w {
                best = cand;
                lo = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                hi = mid - 1;
            }
        }
        best
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_aligned(
        &mut self,
        pm: &mut Pixmap,
        text: &str,
        ox: f32,
        oy: f32,
        box_w: f32,
        box_h: f32,
        font_size: f32,
        line_height: f32,
        color: CtColor,
        align: TextAlign,
        v_center: bool,
        shadow: bool,
    ) {
        let sx = ox * UI_SCALE;
        let sy = oy * UI_SCALE;
        let sw = box_w * UI_SCALE;
        let sh = box_h * UI_SCALE;
        let fs = font_size * UI_SCALE;
        let lh = line_height * UI_SCALE;

        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(fs, lh));
        buffer.set_size(&mut self.font_system, Some(sw), Some(sh));
        let wrap_mode = if box_h < line_height * 1.6 {
            Wrap::None
        } else {
            Wrap::WordOrGlyph
        };
        buffer.set_wrap(&mut self.font_system, wrap_mode);
        let attrs = Attrs::new().family(Family::SansSerif);
        buffer.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let line_count = buffer.layout_runs().count().max(1);
        let total_h = (line_count as f32) * lh;
        let y_shift = if v_center {
            let mut min_py = i32::MAX;
            let mut max_py = i32::MIN;
            let dummy_col = CtColor::rgba(255, 255, 255, 255);
            for run in buffer.layout_runs() {
                let line_x_shift = match align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => ((sw - run.line_w) * 0.5).max(0.0),
                    TextAlign::Right => (sw - run.line_w).max(0.0),
                };
                let base_y = run.line_y.round() as i32;
                for glyph in run.glyphs.iter() {
                    let physical = glyph.physical((sx + line_x_shift, sy), 1.0);
                    self.swash_cache.with_pixels(
                        &mut self.font_system,
                        physical.cache_key,
                        dummy_col,
                        |_gx, gy, c| {
                            if c.a() >= 24 {
                                let py = base_y + physical.y + gy;
                                min_py = min_py.min(py);
                                max_py = max_py.max(py);
                            }
                        },
                    );
                }
            }
            if min_py <= max_py {
                let ink_mid = (min_py as f32 + max_py as f32) * 0.5;
                let box_mid = sy + sh * 0.5;
                box_mid - ink_mid
            } else {
                ((sh - total_h) * 0.5).max(0.0)
            }
        } else {
            0.0
        };

        let pw = pm.width() as i32;
        let ph = pm.height() as i32;
        let (clip_x0, clip_x1) = if wrap_mode == Wrap::None {
            (
                (sx.floor() as i32 - 1).max(0),
                ((sx + sw).ceil() as i32 + 2).min(pw),
            )
        } else {
            (0, pw)
        };
        let data = pm.data_mut();

        if shadow {
            let shadow_col = CtColor::rgba(10, 8, 22, 255);
            for run in buffer.layout_runs() {
                let line_x_shift = match align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => ((sw - run.line_w) * 0.5).max(0.0),
                    TextAlign::Right => (sw - run.line_w).max(0.0),
                };
                for glyph in run.glyphs.iter() {
                    let physical = glyph.physical((sx + line_x_shift, sy + y_shift), 1.0);
                    self.swash_cache.with_pixels(
                        &mut self.font_system,
                        physical.cache_key,
                        shadow_col,
                        |gx, gy, c| {
                            let px = physical.x + gx;
                            let py = run.line_y.round() as i32 + physical.y + gy + 1;
                            if px < clip_x0 || py < 0 || px >= clip_x1 || py >= ph {
                                return;
                            }
                            let sa = (c.a() as f32 / 255.0) * 0.48;
                            if sa <= 0.001 {
                                return;
                            }
                            let idx = ((py * pw + px) * 4) as usize;
                            let sr = c.r() as f32 * sa;
                            let sg = c.g() as f32 * sa;
                            let sb = c.b() as f32 * sa;
                            let inv = 1.0 - sa;
                            data[idx] =
                                (sr + data[idx] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            data[idx + 1] =
                                (sg + data[idx + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            data[idx + 2] =
                                (sb + data[idx + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                            data[idx + 3] = (sa * 255.0 + data[idx + 3] as f32 * inv)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        },
                    );
                }
            }
        }

        for run in buffer.layout_runs() {
            let line_x_shift = match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => ((sw - run.line_w) * 0.5).max(0.0),
                TextAlign::Right => (sw - run.line_w).max(0.0),
            };
            for glyph in run.glyphs.iter() {
                let physical = glyph.physical((sx + line_x_shift, sy + y_shift), 1.0);
                self.swash_cache.with_pixels(
                    &mut self.font_system,
                    physical.cache_key,
                    color,
                    |gx, gy, c| {
                        let px = physical.x + gx;
                        let py = run.line_y.round() as i32 + physical.y + gy;
                        if px < clip_x0 || py < 0 || px >= clip_x1 || py >= ph {
                            return;
                        }
                        let sa = c.a() as f32 / 255.0;
                        if sa <= 0.001 {
                            return;
                        }
                        let idx = ((py * pw + px) * 4) as usize;
                        let sr = c.r() as f32 * sa;
                        let sg = c.g() as f32 * sa;
                        let sb = c.b() as f32 * sa;
                        let inv = 1.0 - sa;
                        data[idx] = (sr + data[idx] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 1] =
                            (sg + data[idx + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 2] =
                            (sb + data[idx + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                        data[idx + 3] =
                            (sa * 255.0 + data[idx + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                    },
                );
            }
        }
    }
}

#[cfg(test)]
fn build_hud_footer(metrics: &TranscriptMetrics, lang: Lang) -> String {
    build_hud_footer_with_privacy(metrics, lang, false)
}

fn build_hud_footer_with_privacy(
    metrics: &TranscriptMetrics,
    lang: Lang,
    privacy_mode: bool,
) -> String {
    if (metrics.is_running || metrics.live_status_kind.is_error())
        && (metrics.live_status_kind != LiveStatusKind::None || !metrics.live_status.is_empty())
    {
        if metrics.live_status_kind != LiveStatusKind::None {
            if privacy_mode {
                let sanitized = i18n::sanitize_live_status_kind(&metrics.live_status_kind);
                truncate_display_width(&i18n::format_live_status(&sanitized, lang), 22)
            } else {
                truncate_display_width(&i18n::format_live_status(&metrics.live_status_kind, lang), 22)
            }
        } else if privacy_mode {
            truncate_display_width(&i18n::format_live_status(&LiveStatusKind::Thinking, lang), 22)
        } else {
            let localized = i18n::localize_live_status(&metrics.live_status, lang);
            truncate_display_width(&localized, 22)
        }
    } else if !privacy_mode && !metrics.session_title.is_empty() {
        truncate_display_width(&metrics.session_title, 22)
    } else if metrics.today_sessions > 0 {
        i18n::hud_today_sessions_footer(metrics.today_sessions, lang)
    } else {
        String::new()
    }
}

/// Builds a FontSystem strictly from bundled open-source fonts (`assets/fonts/`),
/// falling back ONLY to curated clean system font paths (never scanning broken fonts like `mstmc.ttf`).
pub fn build_font_system(fonts_dir: &Path) -> FontSystem {
    let mut db = fontdb::Database::new();

    if let Ok(entries) = std::fs::read_dir(fonts_dir) {
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
                    .unwrap_or(false)
            })
            .collect();
        paths.sort();
        for p in paths {
            let _ = db.load_font_file(&p);
        }
    }

    if db.is_empty() {
        for sys_font in [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\msyhbd.ttc",
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\meiryo.ttc",
            r"C:\Windows\Fonts\YuGothM.ttc",
            r"C:\Windows\Fonts\simhei.ttf",
        ] {
            let p = Path::new(sys_font);
            if p.exists() {
                let _ = db.load_font_file(p);
            }
        }
    }

    let first_family = db
        .faces()
        .next()
        .and_then(|f| f.families.first().map(|(name, _)| name.clone()));
    if let Some(first_family) = first_family {
        db.set_sans_serif_family(first_family);
    }

    FontSystem::new_with_locale_and_db("zh-CN".to_string(), db)
}

#[allow(clippy::too_many_arguments)]
fn blit_nine_slice(
    dst: &mut Pixmap,
    src: &RgbaImage,
    dx: u32,
    dy: u32,
    dw: u32,
    dh: u32,
    sl: f32,
    st: f32,
    sr: f32,
    sb: f32,
    alpha_scale: f32,
) {
    let (sw, sh) = src.dimensions();
    if sw < 4 || sh < 4 || dw < 4 || dh < 4 {
        return;
    }
    let sx1 = ((sw as f32) * sl).round() as u32;
    let sx2 = sw.saturating_sub(((sw as f32) * sr).round() as u32).max(sx1 + 1);
    let sy1 = ((sh as f32) * st).round() as u32;
    let sy2 = sh.saturating_sub(((sh as f32) * sb).round() as u32).max(sy1 + 1);

    // Keep corners crisp across both large panels and small badges without clamping out small boxes
    let raw_scale = (dw as f32 / sw as f32).min(dh as f32 / sh as f32);
    let corner_scale = raw_scale.clamp(0.06, 0.50);
    let dl = ((sx1 as f32) * corner_scale).round().max(3.0) as u32;
    let dr = (((sw - sx2) as f32) * corner_scale).round().max(3.0) as u32;
    let dt = ((sy1 as f32) * corner_scale).round().max(3.0) as u32;
    let db = (((sh - sy2) as f32) * corner_scale).round().max(3.0) as u32;

    let dl = dl.min(dw / 3);
    let dr = dr.min((dw - dl).min(dw / 3));
    let dt = dt.min(dh / 3);
    let db = db.min((dh - dt).min(dh / 3));

    let sx_ranges = [(0, sx1), (sx1, sx2), (sx2, sw)];
    let sy_ranges = [(0, sy1), (sy1, sy2), (sy2, sh)];
    let dx_ranges = [(0, dl), (dl, dw - dr), (dw - dr, dw)];
    let dy_ranges = [(0, dt), (dt, dh - db), (dh - db, dh)];

    for row in 0..3 {
        let (sy_a, sy_b) = sy_ranges[row];
        let (dy_a, dy_b) = dy_ranges[row];
        if sy_b <= sy_a || dy_b <= dy_a {
            continue;
        }
        for col in 0..3 {
            let (sx_a, sx_b) = sx_ranges[col];
            let (dx_a, dx_b) = dx_ranges[col];
            if sx_b <= sx_a || dx_b <= dx_a {
                continue;
            }
            let patch = imageops::crop_imm(src, sx_a, sy_a, sx_b - sx_a, sy_b - sy_a).to_image();
            let stretched = imageops::resize(
                &patch,
                dx_b - dx_a,
                dy_b - dy_a,
                imageops::FilterType::Triangle,
            );
            blit_straight_rgba_onto_pixmap_alpha(
                dst,
                &stretched,
                (dx + dx_a) as i32,
                (dy + dy_a) as i32,
                alpha_scale,
            );
        }
    }
}

fn blit_straight_rgba_onto_pixmap(dst: &mut Pixmap, src: &RgbaImage, ox: i32, oy: i32) {
    blit_straight_rgba_onto_pixmap_alpha(dst, src, ox, oy, 1.0);
}

fn blit_straight_rgba_onto_pixmap_alpha(
    dst: &mut Pixmap,
    src: &RgbaImage,
    ox: i32,
    oy: i32,
    alpha_scale: f32,
) {
    let pw = dst.width() as i32;
    let ph = dst.height() as i32;
    let (sw, sh) = src.dimensions();
    let data = dst.data_mut();
    for sy in 0..sh {
        let dy = oy + sy as i32;
        if dy < 0 || dy >= ph {
            continue;
        }
        for sx in 0..sw {
            let dx = ox + sx as i32;
            if dx < 0 || dx >= pw {
                continue;
            }
            let p = src.get_pixel(sx, sy);
            let sa = (p[3] as f32 / 255.0) * alpha_scale;
            if sa <= 0.001 {
                continue;
            }
            let idx = ((dy * pw + dx) * 4) as usize;
            let inv = 1.0 - sa;
            data[idx] = (p[0] as f32 * sa + data[idx] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 1] = (p[1] as f32 * sa + data[idx + 1] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 2] = (p[2] as f32 * sa + data[idx + 2] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            data[idx + 3] = (sa * 255.0 + data[idx + 3] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
}

pub fn build_particle_textures() -> [(&'static str, u32, u32, Vec<u8>); 3] {
    let mut hp = Pixmap::new(32, 32).unwrap();
    draw_mini_heart(&mut hp, 16.0, 17.0, 11.0);

    let mut sp = Pixmap::new(32, 32).unwrap();
    let mut pb = PathBuilder::new();
    pb.move_to(16.0, 2.0);
    pb.quad_to(17.5, 14.5, 30.0, 16.0);
    pb.quad_to(17.5, 17.5, 16.0, 30.0);
    pb.quad_to(14.5, 17.5, 2.0, 16.0);
    pb.quad_to(14.5, 14.5, 16.0, 2.0);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(142, 198, 255, 245));
        p.anti_alias = true;
        sp.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }

    let mut zp = Pixmap::new(32, 32).unwrap();
    let mut zpb = PathBuilder::new();
    zpb.move_to(8.0, 8.0);
    zpb.line_to(24.0, 8.0);
    zpb.line_to(8.0, 24.0);
    zpb.line_to(24.0, 24.0);
    if let Some(path) = zpb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(178, 152, 255, 235));
        p.anti_alias = true;
        let mut st = Stroke::default();
        st.width = 3.5;
        zp.stroke_path(&path, &p, &st, Transform::identity(), None);
    }

    [
        ("__particle_heart", 32, 32, hp.data().to_vec()),
        ("__particle_star", 32, 32, sp.data().to_vec()),
        ("__particle_zzz", 32, 32, zp.data().to_vec()),
    ]
}

fn push_round_rect(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let r = r.min(w * 0.5).min(h * 0.5);
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
}

fn draw_mini_heart(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + r * 0.85);
    pb.cubic_to(
        cx - r * 1.35,
        cy + r * 0.1,
        cx - r * 1.0,
        cy - r * 0.95,
        cx,
        cy - r * 0.25,
    );
    pb.cubic_to(
        cx + r * 1.0,
        cy - r * 0.95,
        cx + r * 1.35,
        cy + r * 0.1,
        cx,
        cy + r * 0.85,
    );
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(245, 112, 152, 255));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn bundled_font_loads_without_scanning_windows_fonts() {
        let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("fonts");
        let mut fs = build_font_system(&fonts_dir);
        let families: Vec<String> = fs
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
            .collect();
        assert!(
            !families.is_empty(),
            "bundled Maple Mono CN font should load cleanly"
        );
        assert!(
            families.iter().any(|n| n.contains("Maple")),
            "expected Maple font family, got {:?}",
            families
        );
        let mut buf = Buffer::new(&mut fs, Metrics::new(24.0, 32.0));
        buf.set_text(
            &mut fs,
            "哈基米打工中喵！CTX 167K",
            Attrs::new().family(Family::SansSerif),
            Shaping::Advanced,
        );
        buf.shape_until_scroll(&mut fs, false);
        assert!(buf.layout_runs().count() >= 1);
    }

    #[test]
    fn multi_monitor_ui_flip_stays_strictly_inside_active_monitor() {
        let mon_left = 0;
        let mon_right = 1920; // e.g. Monitor 2 starts at x = 1920
        let sf = 1.0;

        // Pet positioned near right edge of Monitor 1 (next to Monitor 2 seam)
        for pet_x in [1860, 1800, 1720, 960, 120, 60] {
            let layout = compute_ui_layout(
                pet_x,
                mon_left,
                mon_right,
                sf,
                HUD_W,
                147.0,
                true,
                true,
                None,
                [0.0, 0.0],
                None,
            );
            let win_left = pet_x as f32 - PET_ANCHOR_X;
            let b = compute_bubble_rect(pet_x, mon_left, mon_right, sf, layout.side, 224.0, 86.0, false);

            assert!(win_left + b.x >= mon_left as f32);
            assert!(win_left + b.x + b.w <= mon_right as f32);
            assert!(win_left + layout.menu_rect.x >= mon_left as f32);
            assert!(win_left + layout.menu_rect.x + layout.menu_rect.w <= mon_right as f32);
            assert!(win_left + layout.hud_rect.x >= mon_left as f32);
            assert!(win_left + layout.hud_rect.x + layout.hud_rect.w <= mon_right as f32);
        }

        // Near right seam specifically, bubble flips to Left
        let seam = compute_ui_layout(
            1840,
            mon_left,
            mon_right,
            sf,
            HUD_W,
            128.0,
            true,
            true,
            None,
            [0.0, 0.0],
            None,
        );
        assert_eq!(seam.side, UiSide::Left);
    }

    #[test]
    fn side_peek_layout_keeps_hud_outside_perched_window() {
        // Right side peek with generous outside margin (400px): HUD stays strictly right of anchor
        let r_gen = compute_ui_layout(
            1520,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Right),
        );
        assert_eq!(r_gen.side, UiSide::Right);
        assert!(r_gen.hud_rect.x >= PET_ANCHOR_X + 90.0);
        assert!(r_gen.hud_rect.y < WINDOW_H as f32 - r_gen.hud_rect.h);
        assert!(r_gen.menu_rect.x >= PET_ANCHOR_X + 8.0);

        // Right side peek with medium outside margin (220px): still 100% outside window, tucked below face
        let r_med = compute_ui_layout(
            1700,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Right),
        );
        assert!(r_med.hud_rect.x >= PET_ANCHOR_X + 8.0);
        assert!((r_med.hud_rect.y - (WINDOW_H as f32 - 147.0 - 6.0)).abs() < 1.0);

        // Right side peek with tight margin (110px): hugs monitor right edge & tucked below face
        let r_tight = compute_ui_layout(
            1810,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Right),
        );
        let win_left_t = 1810.0 - PET_ANCHOR_X;
        assert!(win_left_t + r_tight.hud_rect.x + r_tight.hud_rect.w <= 1920.0);
        assert!((r_tight.hud_rect.y - (WINDOW_H as f32 - 147.0 - 6.0)).abs() < 1.0);

        // Left side peek mirror checks (400px, 220px, 110px)
        let l_gen = compute_ui_layout(
            400,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Left),
        );
        assert_eq!(l_gen.side, UiSide::Left);
        assert!(l_gen.hud_rect.x + l_gen.hud_rect.w <= PET_ANCHOR_X - 90.0);
        assert!(l_gen.menu_rect.x + l_gen.menu_rect.w <= PET_ANCHOR_X - 8.0);

        let l_med = compute_ui_layout(
            220,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Left),
        );
        assert!(l_med.hud_rect.x + l_med.hud_rect.w <= PET_ANCHOR_X - 8.0);
        assert!((l_med.hud_rect.y - (WINDOW_H as f32 - 147.0 - 6.0)).abs() < 1.0);

        let l_tight = compute_ui_layout(
            110,
            0,
            1920,
            1.0,
            HUD_W,
            147.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Left),
        );
        let win_left_lt = 110.0 - PET_ANCHOR_X;
        assert!(win_left_lt + l_tight.hud_rect.x >= 0.0);
        assert!((l_tight.hud_rect.y - (WINDOW_H as f32 - 147.0 - 6.0)).abs() < 1.0);
    }

    #[test]
    fn hud_footer_never_emits_middle_dot_or_overflow() {
        let mut m = TranscriptMetrics {
            has_data: true,
            model_short: "Hydrogen".into(),
            thinking_effort: "极高".into(),
            session_title: "感觉还可以继续优化测试长度".into(),
            tool_calls_count: 572,
            is_running: false,
            ..Default::default()
        };
        let f1 = build_hud_footer(&m, Lang::Zh);
        assert!(!f1.contains('·'));
        assert!(!f1.contains("工"));

        m.is_running = true;
        m.live_status = "Running unit tests offline".into();
        let f2 = build_hud_footer(&m, Lang::Zh);
        assert!(!f2.contains('·'));
        assert!(f2.ends_with('…'));

        m.live_status = "思考中…".into();
        assert_eq!(build_hud_footer(&m, Lang::En), "Thinking…");
    }

    #[test]
    fn menu_hit_test_maps_top_left_to_toggle_stay_put() {
        let r = RectF {
            x: 100.0,
            y: 100.0,
            w: 164.0,
            h: 172.0,
        };
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 120.0, 120.0),
            Some(QuickAction::ToggleStayPut)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 230.0, 120.0),
            Some(QuickAction::FocusAgy)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 120.0, 185.0),
            Some(QuickAction::ToggleRings)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 230.0, 185.0),
            Some(QuickAction::ToggleSleep)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 120.0, 250.0),
            Some(QuickAction::SaySomething)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 230.0, 250.0),
            Some(QuickAction::QuitApp)
        );
        assert_eq!(
            OverlayUiRasterizer::menu_hit_test(r, 230.0, 190.0),
            Some(QuickAction::ToggleSleep)
        );
    }

    #[test]
    fn ui_theme_parses_hex_and_falls_back_to_defaults() {
        assert_eq!(parse_hex_rgba("#2B1F18"), Some([0x2B, 0x1F, 0x18, 0xFF]));
        assert_eq!(parse_hex_rgba(" #D8B468E0 "), Some([0xD8, 0xB4, 0x68, 0xE0]));
        assert_eq!(parse_hex_rgba("invalid"), None);
        assert_eq!(parse_hex_rgba("#12345"), None);

        let cfg = UiThemeConfig {
            bubble_text: Some("#2B1F18".into()),
            ring_ctx: Some("not-a-color".into()),
            accent_border: Some("#C8A464FF".into()),
            ..UiThemeConfig::default()
        };
        let resolved = ResolvedUiTheme::from_config(Some(&cfg));
        assert_eq!(resolved.bubble_text, [0x2B, 0x1F, 0x18, 0xFF]);
        assert_eq!(resolved.accent_border, [0xC8, 0xA4, 0x64, 0xFF]);
        assert_eq!(
            resolved.ring_ctx,
            ResolvedUiTheme::default().ring_ctx,
            "invalid hex should fall back to default theme color"
        );
    }

    #[test]
    fn reposition_hud_matches_compute_ui_layout_ring_centers() {
        let base = compute_ui_layout(960, 0, 1920, 1.0, HUD_W, 147.0, true, true, None, [0.0, 0.0], None);
        let mut smooth = base;
        smooth.reposition_hud(base.hud_rect.x, base.hud_rect.y, true, true);
        assert_eq!(smooth.ctx_ring_center, base.ctx_ring_center);
        assert_eq!(smooth.quota_ring_center, base.quota_ring_center);

        let vx = 42.5;
        let vy = 118.25;
        smooth.reposition_hud(vx, vy, true, true);
        assert_eq!(smooth.hud_rect.x, vx);
        assert_eq!(smooth.hud_rect.y, vy);
        assert_eq!(
            smooth.ctx_ring_center,
            [vx + HUD_RING_X, vy + HUD_ROW_TOP + HUD_RING_CENTER_Y_OFFSET]
        );
        assert_eq!(
            smooth.quota_ring_center,
            [
                vx + HUD_RING_X,
                vy + HUD_ROW_TOP + HUD_ROW_STRIDE + HUD_RING_CENTER_Y_OFFSET
            ]
        );

        smooth.reposition_hud(vx, vy, false, true);
        assert_eq!(
            smooth.quota_ring_center,
            [vx + HUD_RING_X, vy + HUD_ROW_TOP + HUD_RING_CENTER_Y_OFFSET]
        );
    }

    #[test]
    fn audit_hex_menu_gaps_hud_cache_key_and_bubble_truncation() {
        // Non-ASCII hex digits and signed prefixes must be rejected
        assert_eq!(parse_hex_rgba("#ＡＢＣＤＥＦ"), None);
        assert_eq!(parse_hex_rgba("#红绿蓝000"), None);
        assert_eq!(parse_hex_rgba("#+1+2+3"), None);

        // Outer border and center gap between cells must not hit any action
        let r = RectF {
            x: 100.0,
            y: 100.0,
            w: 196.0,
            h: 158.0,
        };
        assert_eq!(OverlayUiRasterizer::menu_hit_test(r, 104.0, 104.0), None);
        assert_eq!(OverlayUiRasterizer::menu_hit_test(r, 198.0, 130.0), None);
        assert_eq!(OverlayUiRasterizer::menu_hit_test(r, 150.0, 158.0), None);

        // HudCacheKey must differentiate input_tokens, cache_hit_i32, and tp_weekly_i32
        let base = HudCacheKey {
            lang: Lang::Zh,
            privacy_mode: false,
            has_ctx: true,
            ctx_known: true,
            has_quota: true,
            model_short: "Gemini".into(),
            thinking_effort: String::new(),
            live_status_kind: LiveStatusKind::None,
            live_status_fallback: String::new(),
            total_prompt_tokens: 1000,
            total_input_tokens: 500,
            total_output_tokens: 100,
            input_tokens: 500,
            ctx_pct_i32: 10,
            cache_hit_i32: 50,
            session_title: String::new(),
            turn_count: 1,
            tool_calls_count: 0,
            is_running: false,
            active_sessions: 1,
            today_sessions: 1,
            primary_pct_i32: Some(80),
            primary_label: "5h",
            primary_is_3p: false,
            secondary_label: "Wk",
            secondary_pct_i32: Some(90),
            reset_label: String::new(),
            secondary_reset_label: String::new(),
            five_h_reset_label: String::new(),
            weekly_reset_label: String::new(),
            gemini_5h_i32: Some(80),
            gemini_weekly_i32: Some(90),
            tp_5h_i32: Some(100),
            tp_weekly_i32: Some(100),
            expanded: false,
        };
        let mut diff_in = base.clone();
        diff_in.input_tokens = 600;
        let mut diff_cache = base.clone();
        diff_cache.cache_hit_i32 = 55;
        let mut diff_tp_wk = base.clone();
        diff_tp_wk.tp_weekly_i32 = Some(75);
        let mut diff_g5 = base.clone();
        diff_g5.gemini_5h_i32 = Some(60);
        let mut diff_gw = base.clone();
        diff_gw.gemini_weekly_i32 = Some(50);
        let mut diff_sec_reset = base.clone();
        diff_sec_reset.secondary_reset_label = "5天后".into();
        let mut diff_5h_reset = base.clone();
        diff_5h_reset.five_h_reset_label = "3小时后".into();
        let mut diff_is_3p = base.clone();
        diff_is_3p.primary_is_3p = true;
        assert_ne!(base, diff_in);
        assert_ne!(base, diff_cache);
        assert_ne!(base, diff_tp_wk);
        assert_ne!(base, diff_g5);
        assert_ne!(base, diff_gw);
        assert_ne!(base, diff_sec_reset);
        assert_ne!(base, diff_5h_reset);
        assert_ne!(base, diff_is_3p);

        // fit_bubble_text caps very long text to <= 4 lines ending with ellipsis
        let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
        let empty_pack = PackSource::from_zip_bytes(
            PathBuf::from("empty.zip"),
            crate::pack_source::build_test_zip(&[("pack.toml", b"", 0)]),
        )
        .unwrap();
        let mut raster = OverlayUiRasterizer::new_from_source(&fonts_dir, &empty_pack, None, Lang::Zh);
        let long = "这是一段非常非常长的测试台词用于确认气泡最多只显示四行并且多余内容会自动截断加上省略号，绝对不会遮挡整个桌面窗口！".repeat(4);
        let fitted = raster.fit_bubble_text(&long);
        assert!(fitted.ends_with('…'), "expected ellipsis truncation, got: {fitted}");
        assert!(fitted.len() < long.len());

        // HUD renders compact and expanded reset countdowns cleanly, including 3P without Gemini fallback
        let now = Utc::now();
        let metrics = TranscriptMetrics {
            has_data: true,
            ctx_known: true,
            model_short: "Gemini".into(),
            model_family: "gemini".into(),
            total_prompt_tokens: 96_000,
            total_input_tokens: 96_000,
            total_output_tokens: 2_000,
            ctx_pct: 0.1,
            cache_hit_pct: 0.97,
            today_sessions: 3,
            active_sessions: 1,
            ..Default::default()
        };
        let quota = QuotaStatus {
            available: true,
            gemini_5h: Some(0.57),
            gemini_5h_reset_at: Some(now + chrono::Duration::minutes(4 * 60 + 4)),
            gemini_weekly: Some(0.55),
            gemini_weekly_reset_at: Some(now + chrono::Duration::hours(5 * 24 + 3)),
            ..Default::default()
        };
        raster.prepare_hud_with_privacy(&metrics, &quota, false, false);
        let compact_h = raster.cached_hud().expect("compact hud").logical_h;
        let compact_key = raster.last_hud_key.as_ref().expect("compact key");
        assert_eq!(compact_key.primary_label, "5h");
        assert!(!compact_key.five_h_reset_label.is_empty());
        assert!(!compact_key.weekly_reset_label.is_empty());
        assert_eq!(compact_key.secondary_reset_label, compact_key.weekly_reset_label);

        raster.prepare_hud_with_privacy(&metrics, &quota, true, false);
        let expanded_h = raster.cached_hud().expect("expanded hud").logical_h;
        assert!(expanded_h > compact_h, "expanded HUD should include reset detail rows");

        let expanded_layout = compute_ui_layout(
            960,
            0,
            1920,
            1.0,
            HUD_W,
            expanded_h,
            true,
            true,
            None,
            [0.0, 0.0],
            None,
        );
        assert!(
            expanded_layout.hud_rect.y + expanded_layout.hud_rect.h <= PET_SEAT_Y,
            "expanded HUD must grow upward above PET_SEAT_Y so CornerRest never clips behind taskbar"
        );
        // Extreme hud_h in side_peek_outside must not panic in clamp
        let _extreme = compute_ui_layout(
            1520,
            0,
            1920,
            1.0,
            HUD_W,
            390.0,
            true,
            true,
            None,
            [0.0, 0.0],
            Some(UiSide::Right),
        );
        // Single-line model header truncation respects exact pixel budget
        let fitted_model = raster.fit_single_line_text("deepseek-chat-v3", 78.0, 12.4, 15.5);
        assert!(fitted_model.ends_with('…'), "expected ellipsis, got: {fitted_model}");
        assert!(raster.measure_text(&fitted_model, 312.0, 12.4, 15.5).0 <= 78.0);
        // StepError remains visible in footer even when is_running == false
        let err_metrics = TranscriptMetrics {
            is_running: false,
            live_status_kind: LiveStatusKind::StepError,
            ..Default::default()
        };
        assert_eq!(build_hud_footer_with_privacy(&err_metrics, Lang::Zh, false), "步骤出错");
        assert_eq!(build_hud_footer_with_privacy(&err_metrics, Lang::En, true), "Step Error");

        let metrics_3p = TranscriptMetrics {
            model_family: "claude".into(),
            ..metrics
        };
        let quota_3p_only = QuotaStatus {
            available: true,
            gemini_weekly: Some(0.88),
            gemini_weekly_reset_at: Some(now + chrono::Duration::days(6)),
            third_party_weekly: Some(0.42),
            ..Default::default()
        };
        raster.prepare_hud_with_privacy(&metrics_3p, &quota_3p_only, true, false);
        let key_3p = raster.last_hud_key.as_ref().expect("3p key");
        assert!(key_3p.primary_is_3p);
        assert_eq!(key_3p.secondary_label, "G5h");
        assert!(
            key_3p.weekly_reset_label.is_empty(),
            "3P weekly reset must not fall back to Gemini weekly reset"
        );

        // Fallback to 3P weekly-only with Gemini model family must still mark primary_is_3p and blank secondary_label
        let metrics_gem = TranscriptMetrics {
            model_family: "gemini".into(),
            ..metrics_3p
        };
        let quota_fb_3p_wk = QuotaStatus {
            available: true,
            third_party_weekly: Some(0.35),
            third_party_weekly_reset_at: Some(now + chrono::Duration::days(2)),
            ..Default::default()
        };
        raster.prepare_hud_with_privacy(&metrics_gem, &quota_fb_3p_wk, true, false);
        let key_fb = raster.last_hud_key.as_ref().expect("fallback 3p key");
        assert!(key_fb.primary_is_3p);
        assert_eq!(key_fb.secondary_label, "");
        assert!(!key_fb.weekly_reset_label.is_empty());
    }
}

fn draw_pin_fallback_icon(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    scale: f32,
    active: bool,
    theme: &ResolvedUiTheme,
) {
    let gold = ResolvedUiTheme::skia(theme.accent_border);
    let body = ResolvedUiTheme::skia_alpha(
        theme.hud_quota_accent,
        if active { 255 } else { 220 },
    );

    let mut head = PathBuilder::new();
    head.push_circle(cx + 2.5 * scale, cy - 3.5 * scale, 4.2 * scale);
    if let Some(p) = head.finish() {
        let mut fill = Paint::default();
        fill.set_color(body);
        fill.anti_alias = true;
        pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
        let mut st_paint = Paint::default();
        st_paint.set_color(gold);
        st_paint.anti_alias = true;
        let mut st = Stroke::default();
        st.width = 1.2 * scale;
        pm.stroke_path(&p, &st_paint, &st, Transform::identity(), None);
    }

    let mut needle = PathBuilder::new();
    needle.move_to(cx + 0.5 * scale, cy - 1.0 * scale);
    needle.line_to(cx - 5.2 * scale, cy + 6.8 * scale);
    if let Some(p) = needle.finish() {
        let mut st_paint = Paint::default();
        st_paint.set_color(gold);
        st_paint.anti_alias = true;
        let mut st = Stroke::default();
        st.width = 1.5 * scale;
        pm.stroke_path(&p, &st_paint, &st, Transform::identity(), None);
    }
}
