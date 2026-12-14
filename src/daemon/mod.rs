pub mod tray;

use crate::config::AppConfig;
use crate::daemon::tray::{TrayAction, TrayHandle, init_tray};
use crate::dialogue::DialogueEngine;
use crate::hook::{HookEventKind, HookPayload};
use crate::i18n::{self, LangSetting};
use crate::ipc::server::{PipeServerGuard, start_pipe_server};
use crate::pack_source::PackSource;
use crate::platform::{
    DesktopPlatform, IdlePlaySpot, IdlePlaySpotKind, PerchTarget, ScreenRect, default_platform,
};
use crate::puppet::controller::{MotionStyle, ParticleKind, PuppetController, WorkVariant};
use crate::puppet::{PET_ANCHOR_X, PET_SEAT_Y, PetHitZone, PuppetAssets, WINDOW_H, WINDOW_W};
use crate::render::overlay_ui::{
    HUD_W, OverlayUiRasterizer, QuickAction, RectF, UiLayoutRects, compute_bubble_rect,
    compute_ui_layout,
};
use crate::render::{FrameOverlayState, WgpuRenderer};
use crate::rig_schema::{discover_packs_in, load_pack_manifest};
use crate::state::{Expression, FactAggregator, PetActivity, PetPosture};
use crate::telemetry::quota::{QuotaStatus, QuotaTracker};
use crate::telemetry::transcript::{TranscriptEvent, TranscriptTracker, scan_brain_sessions};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rand::Rng;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId, WindowLevel};

const IDLE_SLEEP_SECS: f32 = 240.0;

#[derive(Debug)]
pub enum AppEvent {
    Hook(HookPayload),
    TranscriptChanged,
    QuotaUpdated(QuotaStatus),
    TrayClick,
    TrayMenu(TrayAction),
}

struct BubbleState {
    text: String,
    expires_at: Instant,
    shown_at: Instant,
}

struct IdlePlayState {
    spot: IdlePlaySpot,
    phase: IdlePlayPhase,
    move_dir: f32,
    glide_z_hwnd: Option<isize>,
    in_place_tea: bool,
}

struct HudTinkerState {
    started_at: Instant,
    until: Instant,
    hud_side: f32,
    intense: bool,
}

enum IdlePlayPhase {
    Gliding {
        start_pos: [i32; 2],
        target_pos: [i32; 2],
        elapsed: f32,
        duration: f32,
    },
    Playing {
        until: Instant,
    },
}

struct WindowFallState {
    phase: WindowFallPhase,
}

enum WindowFallPhase {
    Startled {
        pos: [i32; 2],
        elapsed: f32,
        duration: f32,
    },
    Gliding {
        start_pos: [i32; 2],
        target_pos: [i32; 2],
        elapsed: f32,
        duration: f32,
        drift_dir: f32,
    },
}

struct HeadpatDetector {
    last_x: f32,
    dir: i8,
    reversals: u32,
    window_start: Instant,
    cooldown_until: Instant,
}

impl Default for HeadpatDetector {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            last_x: 0.0,
            dir: 0,
            reversals: 0,
            window_start: now,
            cooldown_until: now,
        }
    }
}

impl HeadpatDetector {
    fn feed(&mut self, x: f32, now: Instant) -> bool {
        if now < self.cooldown_until {
            self.last_x = x;
            return false;
        }
        if now.duration_since(self.window_start) > Duration::from_millis(1200) {
            self.reversals = 0;
            self.dir = 0;
            self.window_start = now;
        }
        let dx = x - self.last_x;
        if dx.abs() >= 6.0 {
            let new_dir = if dx > 0.0 { 1 } else { -1 };
            if self.dir != 0 && new_dir != self.dir {
                self.reversals += 1;
            }
            self.dir = new_dir;
            self.last_x = x;
            if self.reversals >= 3 {
                self.reversals = 0;
                self.dir = 0;
                self.cooldown_until = now + Duration::from_millis(1400);
                return true;
            }
        }
        false
    }
}

pub fn run_daemon() -> Result<(), String> {
    let config = AppConfig::load_or_default();
    let lang = config.resolved_lang();
    let search_dirs = config.pack_search_dirs();
    let pack_path = config.resolve_pack_dir();
    let fonts_dir = config.resolve_fonts_dir();

    let pack_source = PackSource::open(&pack_path)?;
    let manifest = load_pack_manifest(&pack_source).ok();
    let pack_icon_rel = manifest
        .as_ref()
        .map(|m| m.icon.as_str())
        .unwrap_or("icon.png");
    let pack_display_name = manifest
        .as_ref()
        .map(|m| m.display_name(lang))
        .unwrap_or(&config.active_pack);

    let assets = PuppetAssets::load_from_source(&pack_source)?;
    let dialogue = DialogueEngine::load_from_pack_for_lang(
        &pack_source,
        manifest.as_ref().and_then(|m| m.dialogue_for(lang)),
        config.dialogue_path.as_deref(),
        &config.resolve_default_dialogue_path_for(lang),
        lang,
    )?;

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .map_err(|e| format!("create event loop: {e}"))?;
    let proxy = event_loop.create_proxy();

    let tray = init_tray(
        &pack_source,
        pack_icon_rel,
        pack_display_name,
        &search_dirs,
        &config,
        lang,
        proxy.clone(),
    )?;
    let _pipe_guard = {
        let p = proxy.clone();
        start_pipe_server(move |payload| {
            let _ = p.send_event(AppEvent::Hook(payload));
        })
    };

    let mut transcript_tracker = TranscriptTracker::new();
    let brain_scan = scan_brain_sessions();
    transcript_tracker.apply_brain_scan(&brain_scan);
    let mut watched_transcript = brain_scan.latest;
    if let Some(ref tp) = watched_transcript {
        let _ = transcript_tracker.set_path(tp.clone());
    }
    let transcript_watcher =
        start_transcript_watcher(watched_transcript.as_deref(), proxy.clone());

    let mut app = DaemonApp::new(
        config,
        &pack_source,
        &fonts_dir,
        assets,
        dialogue,
        transcript_tracker,
        watched_transcript.take(),
        transcript_watcher,
        proxy,
        tray,
        _pipe_guard,
    );

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event_loop error: {e}"))
}

struct DaemonApp {
    config: AppConfig,
    assets: PuppetAssets,
    puppet: PuppetController,
    dialogue: DialogueEngine,
    agg: FactAggregator,
    transcript: TranscriptTracker,
    watched_transcript_path: Option<PathBuf>,
    transcript_watcher: Option<RecommendedWatcher>,
    quota: QuotaTracker,
    last_quota: QuotaStatus,
    platform: Box<dyn DesktopPlatform>,
    ui_raster: OverlayUiRasterizer,
    proxy: EventLoopProxy<AppEvent>,
    _tray: TrayHandle,
    _pipe_guard: PipeServerGuard,

    window: Option<Arc<Window>>,
    self_hwnd: isize,
    renderer: Option<WgpuRenderer>,
    visible: bool,
    menu_open: bool,
    hud_expanded: bool,
    hovered_action: Option<QuickAction>,
    bubble: Option<BubbleState>,
    last_layout: UiLayoutRects,
    hud_visual_pos: Option<[f32; 2]>,
    hud_animating: bool,
    last_bubble_rect: Option<RectF>,
    last_hittest: bool,
    last_frame: Instant,
    next_frame_at: Instant,
    redraw_scheduled: bool,
    fully_occluded: bool,
    motion_clock: f32,
    idle_quip_timer: Instant,
    last_transcript_scan: Instant,
    last_transcript_poll: Instant,
    last_live_broadcast: Instant,
    last_stop_hook_at: Instant,
    last_active_follow_scan: Instant,

    drag_active: bool,
    drag_moved: bool,
    drag_announced: bool,
    drag_perch_preview: Option<(PerchTarget, bool)>,
    pressed_zone: PetHitZone,
    drag_start_cursor: [i32; 2],
    drag_start_win: [i32; 2],
    drag_last_cursor_x: i32,
    drag_vx: f32,

    perched_hwnd: Option<isize>,
    perch_rel_x: i32,
    perch_anchor_x: i32,
    last_perch_rect: Option<ScreenRect>,
    shake_energy: f32,
    shake_cooldown_until: Instant,

    stroll_target_x: Option<f32>,
    stroll_rel_x_f: f32,
    stroll_dir: i32,
    stroll_next_at: Instant,

    idle_play: Option<IdlePlayState>,
    next_idle_play_at: Instant,
    idle_play_seq: usize,
    hud_tinker: Option<HudTinkerState>,
    work_variant_clock: f32,
    work_variant_idx: usize,
    last_announced_session_title: String,
    last_session_switch_at: Instant,
    window_fall: Option<WindowFallState>,

    headpat_detector: HeadpatDetector,
}

impl DaemonApp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        config: AppConfig,
        pack: &PackSource,
        fonts_dir: &Path,
        assets: PuppetAssets,
        dialogue: DialogueEngine,
        transcript: TranscriptTracker,
        watched_transcript_path: Option<PathBuf>,
        transcript_watcher: Option<RecommendedWatcher>,
        proxy: EventLoopProxy<AppEvent>,
        tray: TrayHandle,
        pipe_guard: PipeServerGuard,
    ) -> Self {
        let puppet = PuppetController::new(&assets);
        let mut agg = FactAggregator::new();
        agg.hud_hidden = !config.show_rings;
        agg.update_metrics(&transcript.metrics);
        let initial_session_title = transcript.metrics.session_title.clone();
        let quota = QuotaTracker::new(config.agy_bin.clone());
        let lang = config.resolved_lang();
        let ui_raster =
            OverlayUiRasterizer::new_from_source(fonts_dir, pack, assets.rig.ui.as_ref(), lang);
        let now = Instant::now();
        let last_layout = compute_ui_layout(
            PET_ANCHOR_X as i32,
            0,
            1920,
            1.0,
            HUD_W,
            82.0,
            false,
            false,
            None,
            [0.0, 0.0],
        );

        Self {
            config,
            assets,
            puppet,
            dialogue,
            agg,
            transcript,
            watched_transcript_path,
            transcript_watcher,
            quota,
            last_quota: QuotaStatus::default(),
            platform: default_platform(),
            ui_raster,
            proxy,
            _tray: tray,
            _pipe_guard: pipe_guard,
            window: None,
            self_hwnd: 0,
            renderer: None,
            visible: true,
            menu_open: false,
            hud_expanded: false,
            hovered_action: None,
            bubble: None,
            last_layout,
            hud_visual_pos: None,
            hud_animating: false,
            last_bubble_rect: None,
            last_hittest: true,
            last_frame: now,
            next_frame_at: now,
            redraw_scheduled: false,
            fully_occluded: false,
            motion_clock: 0.0,
            idle_quip_timer: now,
            last_transcript_scan: now,
            last_transcript_poll: now,
            last_live_broadcast: now - Duration::from_secs(30),
            last_stop_hook_at: now - Duration::from_secs(30),
            last_active_follow_scan: now,
            drag_active: false,
            drag_moved: false,
            drag_announced: false,
            drag_perch_preview: None,
            pressed_zone: PetHitZone::None,
            drag_start_cursor: [0, 0],
            drag_start_win: [0, 0],
            drag_last_cursor_x: 0,
            drag_vx: 0.0,
            perched_hwnd: None,
            perch_rel_x: 120,
            perch_anchor_x: 120,
            last_perch_rect: None,
            shake_energy: 0.0,
            shake_cooldown_until: now,
            stroll_target_x: None,
            stroll_rel_x_f: 120.0,
            stroll_dir: 1,
            stroll_next_at: now + Duration::from_secs(36),
            idle_play: None,
            next_idle_play_at: now + Duration::from_secs(34),
            idle_play_seq: 0,
            hud_tinker: None,
            work_variant_clock: 0.0,
            work_variant_idx: 0,
            last_announced_session_title: initial_session_title,
            last_session_switch_at: now - Duration::from_secs(30),
            window_fall: None,
            headpat_detector: HeadpatDetector::default(),
        }
    }

    fn headroom_px(&self, sf: f32) -> i32 {
        Self::headroom_for(self.config.pet_scale, sf)
    }

    fn headroom_for(pet_scale: f32, sf: f32) -> i32 {
        (224.0 * pet_scale * sf).round() as i32
    }

    fn pet_screen_bounds(pet_sx: i32, seat_sy: i32, sf: f32) -> ScreenRect {
        let half_w = (64.0 * sf).round() as i32;
        let head_h = (180.0 * sf).round() as i32;
        let leg_h = (32.0 * sf).round() as i32;
        ScreenRect {
            left: pet_sx - half_w,
            top: seat_sy - head_h,
            right: pet_sx + half_w,
            bottom: seat_sy + leg_h,
        }
    }

    fn overlay_bounds_with_hud(
        pet_sx: i32,
        seat_sy: i32,
        win_x: i32,
        win_y: i32,
        sf: f32,
        hud_rect: Option<RectF>,
    ) -> ScreenRect {
        let mut b = Self::pet_screen_bounds(pet_sx, seat_sy, sf);
        if let Some(hr) = hud_rect {
            b.left = b.left.min(win_x + (hr.x * sf).floor() as i32);
            b.top = b.top.min(win_y + (hr.y * sf).floor() as i32);
            b.right = b.right.max(win_x + ((hr.x + hr.w) * sf).ceil() as i32);
            b.bottom = b.bottom.max(win_y + ((hr.y + hr.h) * sf).ceil() as i32);
        }
        b
    }

    fn active_hud_rect(&self) -> Option<RectF> {
        (self.config.show_rings && self.ui_raster.cached_hud().is_some())
            .then_some(self.last_layout.hud_rect)
    }

    fn clamp_pos_with(
        platform: &dyn DesktopPlatform,
        pet_scale: f32,
        wx: i32,
        wy: i32,
        sf: f32,
    ) -> (i32, i32) {
        let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
        let seat_y_phys = (PET_SEAT_Y * sf).round() as i32;
        let pet_sx = wx + pet_x_phys;
        let seat_sy = wy + seat_y_phys;
        let wa = platform.monitor_work_area_for_point(pet_sx, seat_sy);
        let pad_x = (62.0 * sf).round() as i32;
        let headroom = Self::headroom_for(pet_scale, sf);
        let clamped_sx = pet_sx.clamp(wa.left + pad_x, (wa.right - pad_x).max(wa.left + pad_x));
        let min_wy = wa.top + 6 - (seat_y_phys - headroom);
        let max_wy = (wa.bottom - seat_y_phys).max(min_wy);
        let clamped_wy = wy.clamp(min_wy, max_wy);
        (clamped_sx - pet_x_phys, clamped_wy)
    }

    fn clamp_window_pos(&self, wx: i32, wy: i32, sf: f32) -> (i32, i32) {
        Self::clamp_pos_with(self.platform.as_ref(), self.config.pet_scale, wx, wy, sf)
    }

    fn bump_redraw_now(&mut self) {
        self.next_frame_at = Instant::now();
    }

    fn target_frame_interval(&self, now: Instant) -> Duration {
        if self.fully_occluded
            && !self.drag_active
            && self.window_fall.is_none()
            && self.idle_play.is_none()
        {
            return Duration::from_millis(250);
        }
        if (self.drag_active && self.drag_moved) || self.window_fall.is_some() {
            return Duration::from_millis(16);
        }
        let gliding = matches!(
            self.idle_play.as_ref().map(|p| &p.phase),
            Some(IdlePlayPhase::Gliding { .. })
        );
        if gliding
            || self.hud_animating
            || self.hud_tinker.is_some()
            || self.agg.activity == PetActivity::Strolling
            || self.drag_perch_preview.is_some()
        {
            return Duration::from_millis(22);
        }
        let has_active_particles = self
            .puppet
            .particles
            .iter()
            .any(|p| p.kind != ParticleKind::Zzz);
        let bubble_fading = self
            .bubble
            .as_ref()
            .map(|b| {
                now.duration_since(b.shown_at) < Duration::from_millis(220)
                    || b.expires_at.saturating_duration_since(now) < Duration::from_millis(450)
            })
            .unwrap_or(false);
        if self.agg.is_sleeping()
            && !self.drag_active
            && !self.menu_open
            && !has_active_particles
            && !bubble_fading
            && !self.puppet.has_active_impulse()
        {
            return Duration::from_millis(100);
        }
        if self.drag_active
            || self.last_hittest
            || self.menu_open
            || self.hovered_action.is_some()
            || matches!(
                self.agg.activity,
                PetActivity::Working
                    | PetActivity::Happy
                    | PetActivity::ErrorShock
                    | PetActivity::Playing
            )
            || has_active_particles
            || bubble_fading
            || self.puppet.has_active_impulse()
        {
            return Duration::from_millis(30);
        }
        Duration::from_millis(45)
    }

    fn cancel_idle_play(&mut self, now: Instant) {
        let interrupted_play = self.idle_play.take().is_some();
        let interrupted_tinker = self.hud_tinker.take().is_some();
        let interrupted_fall = self.window_fall.take().is_some();
        if (interrupted_play || interrupted_tinker || interrupted_fall)
            && matches!(
                self.agg.activity,
                PetActivity::Strolling | PetActivity::Playing | PetActivity::ErrorShock
            )
        {
            self.agg.activity = PetActivity::Idle;
            self.agg.expression = Expression::Smile;
        }
        self.stroll_target_x = None;
        self.next_idle_play_at = now + Duration::from_secs(40);
    }

    fn start_hud_tinker(&mut self, intense: bool, speak_easter_egg: bool) {
        if self.drag_active || self.window_fall.is_some() || self.agg.is_sleeping() {
            return;
        }
        if matches!(
            self.idle_play.as_ref().map(|p| &p.phase),
            Some(IdlePlayPhase::Gliding { .. })
        ) {
            return;
        }
        let now = Instant::now();
        self.idle_play = None;
        let hud_side = if self.last_layout.hud_rect.x + self.last_layout.hud_rect.w * 0.5 >= PET_ANCHOR_X {
            1.0
        } else {
            -1.0
        };
        let dur = if intense {
            Duration::from_millis(3600)
        } else {
            Duration::from_millis(2600)
        };
        self.hud_tinker = Some(HudTinkerState {
            started_at: now,
            until: now + dur,
            hud_side,
            intense,
        });
        self.agg.last_activity = now;
        self.agg.activity = PetActivity::Playing;
        self.agg.expression = if intense {
            Expression::Smug
        } else {
            Expression::Jitome
        };
        self.agg.activity_until = Some(now + dur);
        self.puppet.trigger_soft_bounce(if intense { -1.8 } else { -1.0 });
        if speak_easter_egg {
            self.speak("QuotaRefreshed", true);
        }
    }

    fn speak(&mut self, event_kind: &str, force_user: bool) {
        self.speak_with_duration(event_kind, force_user, 7, false);
    }

    fn speak_or_fallback(&mut self, event_kind: &str, fallback_text: &str, secs: u64) {
        if !self.speak_with_duration(event_kind, true, secs, true) {
            self.show_custom_bubble(fallback_text, secs);
        }
    }

    fn speak_with_duration(
        &mut self,
        event_kind: &str,
        force_user: bool,
        secs: u64,
        ignore_mute: bool,
    ) -> bool {
        if self.config.mute_bubbles && !ignore_mute {
            return false;
        }
        let bag = self.agg.snapshot(event_kind);
        if let Some(utt) = self.dialogue.generate(&bag, force_user) {
            tracing::debug!("spoke [{}]: {}", utt.topic, utt.text);
            if let Some(expr) = utt.expression {
                if self.agg.posture != PetPosture::Dragged
                    && self.agg.activity != PetActivity::Sleeping
                {
                    self.agg.expression = expr;
                }
            }
            let now = Instant::now();
            self.bubble = Some(BubbleState {
                text: utt.text,
                shown_at: now,
                expires_at: now + Duration::from_secs(secs),
            });
            true
        } else {
            false
        }
    }

    fn show_custom_bubble(&mut self, text: impl Into<String>, secs: u64) {
        let now = Instant::now();
        self.bubble = Some(BubbleState {
            text: text.into(),
            shown_at: now,
            expires_at: now + Duration::from_secs(secs),
        });
    }

    fn corner_rest_pos(&self, use_cursor_monitor: bool) -> Option<[i32; 2]> {
        let win = self.window.as_ref()?;
        let sf = win.scale_factor() as f32;
        let wa = if use_cursor_monitor {
            if let Some([cx, cy]) = self.platform.cursor_pos() {
                self.platform.monitor_work_area_for_point(cx, cy)
            } else {
                self.platform.work_area()
            }
        } else if let Ok(pos) = win.outer_position() {
            let pet_sx = pos.x + (PET_ANCHOR_X * sf).round() as i32;
            let seat_sy = pos.y + (PET_SEAT_Y * sf).round() as i32;
            self.platform.monitor_work_area_for_point(pet_sx, seat_sy)
        } else {
            self.platform.work_area()
        };

        let win_w = (WINDOW_W as f32 * sf).round() as i32;
        let seat_y = (PET_SEAT_Y * sf).round() as i32;
        let raw_x = wa.right - win_w + ((WINDOW_W as f32 - PET_ANCHOR_X - 110.0) * sf).round() as i32;
        let raw_y = wa.bottom - seat_y - 4;
        let (x, y) = self.clamp_window_pos(raw_x, raw_y, sf);
        Some([x, y])
    }

    fn snap_to_corner(&mut self, use_cursor_monitor: bool) {
        self.cancel_idle_play(Instant::now());
        self.agg.posture = PetPosture::CornerRest;
        if matches!(
            self.agg.activity,
            PetActivity::Strolling | PetActivity::Playing | PetActivity::ErrorShock
        ) {
            self.agg.activity = PetActivity::Idle;
            self.agg.expression = Expression::Smile;
        }
        self.perched_hwnd = None;
        self.last_perch_rect = None;
        self.platform
            .set_always_on_top(self.self_hwnd, self.config.always_on_top);

        if let Some([x, y]) = self.corner_rest_pos(use_cursor_monitor) {
            if let Some(win) = &self.window {
                win.set_outer_position(PhysicalPosition::new(x, y));
            }
        }
    }

    fn start_window_fall(&mut self, now: Instant) {
        self.idle_play = None;
        self.stroll_target_x = None;
        self.perched_hwnd = None;
        self.last_perch_rect = None;
        self.platform
            .set_always_on_top(self.self_hwnd, self.config.always_on_top);

        let cur = self
            .window
            .as_ref()
            .and_then(|w| w.outer_position().ok())
            .map(|p| [p.x, p.y]);
        let dst = self.corner_rest_pos(false);
        let (Some(start_pos), Some(target_pos)) = (cur, dst) else {
            self.snap_to_corner(false);
            return;
        };

        let dist = (((target_pos[0] - start_pos[0]) as f32).hypot((target_pos[1] - start_pos[1]) as f32))
            .abs();
        if dist < 28.0 {
            self.snap_to_corner(false);
            self.puppet.trigger_bounce(-2.2);
            return;
        }

        self.agg.posture = PetPosture::Grounded;
        self.agg.activity = PetActivity::ErrorShock;
        self.agg.expression = Expression::Surprised;
        self.agg.activity_until = None;
        self.agg.last_activity = now;
        self.puppet.trigger_startled_burst();
        self.speak("WindowDrop", true);
        self.window_fall = Some(WindowFallState {
            phase: WindowFallPhase::Startled {
                pos: start_pos,
                elapsed: 0.0,
                duration: 0.36,
            },
        });
    }

    fn reattach_transcript(&mut self, p: PathBuf, emit_switch: bool) {
        let prev_path = self.watched_transcript_path.clone();
        if let Some(m) = self.transcript.set_path(p.clone()) {
            self.agg.update_metrics(&m);
        }
        self.watched_transcript_path = Some(p.clone());
        self.transcript_watcher =
            start_transcript_watcher(Some(p.as_path()), self.proxy.clone());

        if emit_switch && prev_path.is_some() {
            let title = self.transcript.metrics.session_title.clone();
            let now = Instant::now();
            if !title.is_empty()
                && title != self.last_announced_session_title
                && now.duration_since(self.last_session_switch_at) >= Duration::from_secs(25)
            {
                self.handle_transcript_events(vec![TranscriptEvent::SessionSwitched { title }]);
            }
        }
    }

    fn handle_transcript_events(&mut self, events: Vec<TranscriptEvent>) {
        if events.is_empty() {
            return;
        }
        let now = Instant::now();
        for ev in events {
            match ev {
                TranscriptEvent::SessionSwitched { title } => {
                    self.agg.session_title = title.clone();
                    self.last_announced_session_title = title;
                    self.last_session_switch_at = now;
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(6)
                    {
                        self.last_live_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.2);
                        self.speak("SessionSwitched", false);
                    }
                }
                TranscriptEvent::WaitingUserInput => {
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles {
                        self.last_live_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.8);
                        self.speak("WaitingUserInput", true);
                    }
                }
                TranscriptEvent::StepError { detail } => {
                    self.agg.record_transcript_error(&detail);
                    self.agg.mark_live_agy_state(false, true, false);
                    if !self.config.mute_bubbles
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(12)
                    {
                        self.last_live_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.6);
                        self.speak("StepError", false);
                    }
                }
                TranscriptEvent::StepSucceeded => {
                    self.agg.clear_transcript_error();
                }
                TranscriptEvent::PlanTransition { entering_exec } => {
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(8)
                    {
                        self.last_live_broadcast = now;
                        let key = if entering_exec {
                            "PlanToExec"
                        } else {
                            "PlanToReview"
                        };
                        self.speak(key, false);
                    }
                }
                TranscriptEvent::StepProgress {
                    active_step,
                    done,
                    total,
                } => {
                    self.agg.active_step = active_step;
                    self.agg.step_done = done;
                    self.agg.step_total = total;
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(10)
                    {
                        self.last_live_broadcast = now;
                        self.speak("StepProgress", false);
                    }
                }
                TranscriptEvent::FocusUpdated { focus } => {
                    self.agg.focus_summary = focus;
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles
                        && self.bubble.is_none()
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(12)
                    {
                        self.last_live_broadcast = now;
                        self.speak("FocusUpdated", false);
                    }
                }
                TranscriptEvent::ToolActivity {
                    summary,
                    tool_name,
                    command,
                    file_path,
                } => {
                    self.agg.tool_summary = summary;
                    if let Some(cmd) = command.as_deref() {
                        self.agg.record_transcript_command(cmd);
                    }
                    if let Some(fp) = file_path.as_deref() {
                        self.agg.record_transcript_file(&tool_name, fp);
                    }
                    self.agg.mark_live_agy_state(true, false, false);
                    if !self.config.mute_bubbles
                        && self.bubble.is_none()
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(12)
                    {
                        self.last_live_broadcast = now;
                        self.speak("ToolActivity", false);
                    }
                }
                TranscriptEvent::FileTouched {
                    tool_name,
                    file_path,
                } => {
                    self.agg.record_transcript_file(&tool_name, &file_path);
                    self.agg.mark_live_agy_state(true, false, false);
                }
                TranscriptEvent::TurnCompleted => {
                    self.agg.mark_live_agy_state(false, false, true);
                    if now.duration_since(self.last_stop_hook_at) > Duration::from_secs(4)
                        && now.duration_since(self.last_live_broadcast) >= Duration::from_secs(6)
                    {
                        self.last_live_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.6);
                        self.speak("AgyTurnDone", false);
                        let proxy = self.proxy.clone();
                        self.quota.maybe_refresh(false, move |q| {
                            let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
                        });
                    }
                }
            }
        }
    }

    fn handle_hook(&mut self, payload: HookPayload) {
        let kind = payload.kind();
        let prev_activity = self.agg.activity;
        let prev_err = self.agg.error_streak;
        match kind {
            HookEventKind::SessionStart | HookEventKind::Stop => {
                if matches!(
                    self.idle_play.as_ref().map(|p| &p.phase),
                    Some(IdlePlayPhase::Playing { .. })
                ) {
                    self.idle_play = None;
                }
                self.hud_tinker = None;
            }
            HookEventKind::PostToolUse => {
                if !payload.error.as_deref().unwrap_or("").trim().is_empty() {
                    if matches!(
                        self.idle_play.as_ref().map(|p| &p.phase),
                        Some(IdlePlayPhase::Playing { .. })
                    ) {
                        self.idle_play = None;
                    }
                    self.hud_tinker = None;
                }
            }
            _ => {}
        }

        if let Some(tp) = payload.transcript_path.as_deref() {
            let p = PathBuf::from(tp);
            if self.watched_transcript_path.as_ref() != Some(&p) && p.exists() {
                self.reattach_transcript(p, true);
            } else {
                let (m_opt, evs) = self.transcript.poll_incremental_events();
                if let Some(m) = m_opt {
                    self.agg.update_metrics(&m);
                }
                if !evs.is_empty() {
                    self.handle_transcript_events(evs);
                }
            }
        }

        let ev_str = self.agg.ingest_hook(&payload);
        match kind {
            HookEventKind::PostToolUse if self.agg.error_streak > 0 => {
                if prev_err == 0 || self.agg.activity != prev_activity {
                    self.puppet.trigger_soft_bounce(-1.8);
                }
                self.speak(&ev_str, false);
            }
            HookEventKind::Stop => {
                self.last_stop_hook_at = Instant::now();
                if prev_activity != PetActivity::Happy || self.agg.error_streak > 0 {
                    self.puppet.trigger_soft_bounce(-1.6);
                }
                self.speak(&ev_str, false);
                let proxy = self.proxy.clone();
                self.quota.maybe_refresh(false, move |q| {
                    let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
                });
            }
            HookEventKind::SessionStart => {
                self.puppet.trigger_soft_bounce(-1.6);
                self.speak(&ev_str, true);
            }
            HookEventKind::PreToolUse | HookEventKind::PreInvocation => {
                if prev_activity != PetActivity::Working {
                    self.puppet.trigger_soft_bounce(-1.0);
                }
                self.speak(&ev_str, false);
            }
            _ => {}
        }
    }

    fn toggle_stay_put(&mut self) {
        self.config.autonomous_idle_play = !self.config.autonomous_idle_play;
        let _ = self.config.save();
        self._tray.sync_config_checks(&self.config);
        if !self.config.autonomous_idle_play {
            let cancel_remote = matches!(
                self.idle_play.as_ref().map(|p| &p.phase),
                Some(IdlePlayPhase::Gliding { .. })
            ) || self.idle_play.as_ref().is_some_and(|p| {
                !p.in_place_tea && !matches!(p.spot.kind, IdlePlaySpotKind::WindowTop(_))
            });
            if cancel_remote {
                self.cancel_idle_play(Instant::now());
            }
            self.stroll_target_x = None;
            self.perch_anchor_x = self.perch_rel_x;
            let lang = self.config.resolved_lang();
            self.speak_or_fallback(
                "StayPutOn",
                i18n::fallback_stay_put(true, lang),
                3,
            );
        } else {
            let lang = self.config.resolved_lang();
            self.next_idle_play_at = Instant::now() + Duration::from_secs(12);
            self.speak_or_fallback(
                "StayPutOff",
                i18n::fallback_stay_put(false, lang),
                3,
            );
        }
    }

    fn handle_quick_action(&mut self, action: QuickAction) {
        let lang = self.config.resolved_lang();
        match action {
            QuickAction::ToggleStayPut => {
                self.toggle_stay_put();
            }
            QuickAction::FocusAgy => {
                self.menu_open = false;
                if self.platform.focus_antigravity() {
                    self.speak_or_fallback(
                        "FocusAgyOk",
                        i18n::fallback_focus_agy(true, lang),
                        3,
                    );
                } else {
                    self.speak_or_fallback(
                        "FocusAgyMissing",
                        i18n::fallback_focus_agy(false, lang),
                        4,
                    );
                }
            }
            QuickAction::ToggleRings => {
                self.config.show_rings = !self.config.show_rings;
                self.agg.hud_hidden = !self.config.show_rings;
                let _ = self.config.save();
                self._tray.sync_config_checks(&self.config);
            }
            QuickAction::ToggleSleep => {
                self.menu_open = false;
                self.cancel_idle_play(Instant::now());
                let ev = self.agg.toggle_sleep();
                if ev == "Wake" {
                    self.puppet.trigger_bounce(-1.8);
                }
                self.speak(&ev, true);
            }
        }
    }

    fn switch_pack(&mut self, pack_id: &str) {
        let search_dirs = self.config.pack_search_dirs();
        let target_path = discover_packs_in(&search_dirs)
            .into_iter()
            .find(|p| p.manifest.id == pack_id)
            .map(|p| p.dir)
            .unwrap_or_else(|| {
                let packs_dir = self.config.resolve_packs_dir();
                let zip_cand = packs_dir.join(format!("{pack_id}.zip"));
                if zip_cand.is_file() {
                    zip_cand
                } else {
                    packs_dir.join(pack_id)
                }
            });

        let lang = self.config.resolved_lang();
        let pack_source = match PackSource::open(&target_path) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("Failed to open pack {pack_id}: {e}");
                self.show_custom_bubble(i18n::fallback_switch_pack_err(&e, lang), 4);
                return;
            }
        };

        match PuppetAssets::load_from_source(&pack_source) {
            Ok(mut new_assets) => {
                self.config.active_pack = pack_id.to_string();
                self.config.assets_dir = None;
                let _ = self.config.save();

                if let Some(r) = &mut self.renderer {
                    r.upload_character_pack(&new_assets.textures);
                }
                new_assets.release_cpu_rgba();
                self.ui_raster
                    .reload_skin(&pack_source, new_assets.rig.ui.as_ref());
                self.puppet = PuppetController::new(&new_assets);
                self.assets = new_assets;

                let manifest = load_pack_manifest(&pack_source).ok();
                if let Ok(d) = DialogueEngine::load_from_pack_for_lang(
                    &pack_source,
                    manifest.as_ref().and_then(|m| m.dialogue_for(lang)),
                    self.config.dialogue_path.as_deref(),
                    &self.config.resolve_default_dialogue_path_for(lang),
                    lang,
                ) {
                    self.dialogue = d;
                }
                let pack_icon_rel = manifest
                    .as_ref()
                    .map(|m| m.icon.as_str())
                    .unwrap_or("icon.png");
                let display_name = manifest
                    .as_ref()
                    .map(|m| m.display_name(lang).to_string())
                    .unwrap_or_else(|| pack_id.into());
                self._tray.update_pack_identity(
                    &pack_source,
                    pack_icon_rel,
                    &self.config.active_pack,
                    &display_name,
                    lang,
                );
                self._tray.sync_config_checks(&self.config);
                self.menu_open = false;
                self.cancel_idle_play(Instant::now());
                self.bubble = None;
                self.puppet.trigger_bounce(-1.6);
                self.speak("SessionStart", true);
                if self.bubble.is_none() {
                    self.show_custom_bubble(i18n::fallback_switch_pack_ok(&display_name, lang), 4);
                }
            }
            Err(e) => {
                tracing::warn!("Failed to switch pack {pack_id}: {e}");
                self.show_custom_bubble(i18n::fallback_switch_pack_err(&e, lang), 4);
            }
        }
    }

    fn switch_language(&mut self, setting: LangSetting) {
        self.config.language = setting;
        let _ = self.config.save();
        let lang = self.config.resolved_lang();
        self.ui_raster.set_lang(lang);

        let pack_path = self.config.resolve_pack_dir();
        let mut display_name = self.config.active_pack.clone();
        if let Ok(pack_source) = PackSource::open(&pack_path) {
            let manifest = load_pack_manifest(&pack_source).ok();
            if let Ok(d) = DialogueEngine::load_from_pack_for_lang(
                &pack_source,
                manifest.as_ref().and_then(|m| m.dialogue_for(lang)),
                self.config.dialogue_path.as_deref(),
                &self.config.resolve_default_dialogue_path_for(lang),
                lang,
            ) {
                self.dialogue = d;
            }
            if let Some(m) = manifest {
                display_name = m.display_name(lang).to_string();
            }
        }
        self._tray
            .apply_language(lang, setting, &self.config.active_pack, &display_name);
        self._tray.sync_config_checks(&self.config);
        self.menu_open = false;
        self.bubble = None;
        self.puppet.trigger_bounce(-1.4);
        self.speak_or_fallback(
            "SessionStart",
            i18n::fallback_lang_switched(lang),
            4,
        );
    }

    fn handle_tray_action(&mut self, action: TrayAction, event_loop: &ActiveEventLoop) {
        let lang = self.config.resolved_lang();
        match action {
            TrayAction::ToggleVisible => {
                self.visible = !self.visible;
                if let Some(w) = &self.window {
                    w.set_visible(self.visible);
                }
            }
            TrayAction::ToggleAlwaysOnTop => {
                self.config.always_on_top = !self.config.always_on_top;
                let _ = self.config.save();
                self._tray.sync_config_checks(&self.config);
                if !self.agg.is_perched() {
                    self.platform
                        .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                }
                if self.config.always_on_top {
                    self.speak_or_fallback(
                        "AlwaysOnTopOn",
                        i18n::fallback_always_on_top(true, lang),
                        3,
                    );
                } else {
                    self.speak_or_fallback(
                        "AlwaysOnTopOff",
                        i18n::fallback_always_on_top(false, lang),
                        4,
                    );
                }
            }
            TrayAction::ToggleRings => {
                self.config.show_rings = !self.config.show_rings;
                self.agg.hud_hidden = !self.config.show_rings;
                let _ = self.config.save();
                self._tray.sync_config_checks(&self.config);
            }
            TrayAction::TogglePerch => {
                self.config.enable_window_perch = !self.config.enable_window_perch;
                if !self.config.enable_window_perch && self.agg.is_perched() {
                    self.snap_to_corner(false);
                }
                let _ = self.config.save();
                self._tray.sync_config_checks(&self.config);
                if self.config.enable_window_perch {
                    self.speak_or_fallback(
                        "PerchOn",
                        i18n::fallback_perch(true, lang),
                        3,
                    );
                } else {
                    self.speak_or_fallback(
                        "PerchOff",
                        i18n::fallback_perch(false, lang),
                        3,
                    );
                }
            }
            TrayAction::ToggleFollowActive => {
                self.config.follow_active_window = !self.config.follow_active_window;
                let _ = self.config.save();
                self._tray.sync_config_checks(&self.config);
                if self.config.follow_active_window {
                    self.speak_or_fallback(
                        "FollowActiveOn",
                        i18n::fallback_follow_active(true, lang),
                        4,
                    );
                } else {
                    self.speak_or_fallback(
                        "FollowActiveOff",
                        i18n::fallback_follow_active(false, lang),
                        3,
                    );
                }
            }
            TrayAction::ToggleAutonomousPlay => {
                self.toggle_stay_put();
            }
            TrayAction::ResetCorner => {
                self.snap_to_corner(false);
                self.puppet.trigger_bounce(-2.0);
            }
            TrayAction::ReloadDialogue => {
                if self.dialogue.force_reload() {
                    self.speak_or_fallback(
                        "DialogueReloaded",
                        i18n::fallback_dialogue_reloaded(false, lang),
                        4,
                    );
                } else {
                    self.show_custom_bubble(i18n::fallback_dialogue_syntax_error(lang), 4);
                }
            }
            TrayAction::FocusAntigravity => {
                self.handle_quick_action(QuickAction::FocusAgy);
            }
            TrayAction::ToggleSleep => {
                self.handle_quick_action(QuickAction::ToggleSleep);
            }
            TrayAction::RefreshQuota => {
                let proxy = self.proxy.clone();
                self.quota.maybe_refresh(true, move |q| {
                    let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
                });
            }
            TrayAction::TriggerHudEasterEgg => {
                if !self.config.show_rings {
                    self.config.show_rings = true;
                    self.agg.hud_hidden = false;
                    let _ = self.config.save();
                }
                if self.agg.is_sleeping() {
                    self.agg.activity = PetActivity::Idle;
                    self.agg.expression = Expression::Smile;
                }
                self.visible = true;
                if let Some(w) = &self.window {
                    w.set_visible(true);
                }
                self.start_hud_tinker(true, true);
            }
            TrayAction::SwitchPack(pack_id) => {
                self.switch_pack(&pack_id);
            }
            TrayAction::SwitchLanguage(setting) => {
                self.switch_language(setting);
            }
            TrayAction::Quit => {
                event_loop.exit();
            }
        }
    }

    fn local_cursor_pos(&self) -> Option<[f32; 2]> {
        let win = self.window.as_ref()?;
        let cursor = self.platform.cursor_pos()?;
        let pos = win.outer_position().ok()?;
        let sf = win.scale_factor() as f32;
        Some([
            (cursor[0] - pos.x) as f32 / sf,
            (cursor[1] - pos.y) as f32 / sf,
        ])
    }

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.15);
        self.last_frame = now;
        self.motion_clock += dt;

        if self.dialogue.reload_if_changed() {
            let lang = self.config.resolved_lang();
            self.speak_or_fallback(
                "DialogueReloaded",
                i18n::fallback_dialogue_reloaded(true, lang),
                3,
            );
        }

        // Fast 1s incremental transcript poll for responsive zero-hook live AGY telemetry
        if now.duration_since(self.last_transcript_poll) > Duration::from_secs(1) {
            self.last_transcript_poll = now;
            let (m_opt, evs) = self.transcript.poll_incremental_events();
            if m_opt.is_some() || !evs.is_empty() {
                self.agg.update_metrics(&self.transcript.metrics);
                self.handle_transcript_events(evs);
            }
        }

        // Periodically scan for newer non-empty transcript.jsonl & live active session counts
        if now.duration_since(self.last_transcript_scan) > Duration::from_millis(2500) {
            self.last_transcript_scan = now;
            let scan = scan_brain_sessions();
            self.transcript.apply_brain_scan(&scan);
            if let Some(latest) = scan.latest {
                if self.watched_transcript_path.as_ref() != Some(&latest) {
                    self.reattach_transcript(latest, true);
                } else {
                    let (_, evs) = self.transcript.poll_incremental_events();
                    if !evs.is_empty() {
                        self.handle_transcript_events(evs);
                    }
                }
            }
            self.agg.update_metrics(&self.transcript.metrics);
        }

        // Silent automatic sleep transition (no popup bubble so user focus is undisturbed)
        if self.agg.tick_timers(IDLE_SLEEP_SECS).is_some() {
            self.idle_play = None;
            self.window_fall = None;
            self.stroll_target_x = None;
        }

        // Silent background quota refresh when idle (never speaks unprompted)
        if now.duration_since(self.idle_quip_timer) > Duration::from_secs(95) {
            self.idle_quip_timer = now;
            let proxy = self.proxy.clone();
            self.quota.maybe_refresh(false, move |q| {
                let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
            });
        }

        // Expire speech bubble
        if let Some(b) = &self.bubble {
            if now >= b.expires_at {
                self.bubble = None;
            }
        }

        // Window-closed startled fall -> flutter glide -> cushioned corner landing
        if let Some(mut fall) = self.window_fall.take() {
            let mut keep_fall = true;
            match &mut fall.phase {
                WindowFallPhase::Startled {
                    pos,
                    elapsed,
                    duration,
                } => {
                    *elapsed += dt;
                    if *elapsed >= *duration {
                        if let Some(target_pos) = self.corner_rest_pos(false) {
                            let dx = (target_pos[0] - pos[0]) as f32;
                            let dy = (target_pos[1] - pos[1]) as f32;
                            let sf = self
                                .window
                                .as_ref()
                                .map(|w| w.scale_factor() as f32)
                                .unwrap_or(1.0);
                            let dist = dx.hypot(dy) / sf.max(0.5);
                            let glide_dur = (dist / 360.0).clamp(0.75, 1.45);
                            let drift_dir = if dx.abs() > 8.0 { dx.signum() } else { 1.0 };
                            self.agg.expression = Expression::Pout;
                            fall.phase = WindowFallPhase::Gliding {
                                start_pos: *pos,
                                target_pos,
                                elapsed: 0.0,
                                duration: glide_dur,
                                drift_dir,
                            };
                        } else {
                            keep_fall = false;
                        }
                    }
                }
                WindowFallPhase::Gliding {
                    start_pos,
                    target_pos,
                    elapsed,
                    duration,
                    drift_dir,
                } => {
                    *elapsed += dt;
                    let u = (*elapsed / *duration).clamp(0.0, 1.0);
                    let ease_x = u * u * (3.0 - 2.0 * u);
                    let fall_y = 1.0 - (1.0 - u) * (1.0 - u);
                    if let Some(win) = &self.window {
                        let sf = win.scale_factor() as f32;
                        let flutter_x =
                            (u * std::f32::consts::PI * 3.0).sin() * 14.0 * sf * (1.0 - u) * *drift_dir;
                        let nx = (start_pos[0] as f32
                            + (target_pos[0] - start_pos[0]) as f32 * ease_x
                            + flutter_x)
                            .round() as i32;
                        let ny = (start_pos[1] as f32
                            + (target_pos[1] - start_pos[1]) as f32 * fall_y)
                            .round() as i32;
                        let (cx, cy) = Self::clamp_pos_with(
                            self.platform.as_ref(),
                            self.config.pet_scale,
                            nx,
                            ny,
                            sf,
                        );
                        win.set_outer_position(PhysicalPosition::new(cx, cy));
                    }
                    self.drag_vx =
                        ((target_pos[0] - start_pos[0]) as f32 / *duration) * 0.08 * (1.0 - u);
                    if u >= 1.0 {
                        keep_fall = false;
                        self.agg.posture = PetPosture::CornerRest;
                        self.agg.activity = PetActivity::Idle;
                        self.agg.expression = Expression::Smile;
                        self.agg.last_activity = now;
                        self.puppet.trigger_bounce(-2.2);
                        self.puppet.trigger_perch_sparkle();
                    }
                }
            }
            if keep_fall {
                self.window_fall = Some(fall);
            }
        }

        // Silent autonomous idle play:
        // - In Stay-Put mode (!autonomous_idle_play): play only in-place (tea break, HUD polish, perched dangle).
        // - In roaming mode (autonomous_idle_play): also glide between windows, buttons/titles, Start/Tray.
        if !self.drag_active
            && !self.menu_open
            && !self.agg.is_sleeping()
            && self.window_fall.is_none()
            && self.bubble.is_none()
            && self.agg.activity == PetActivity::Idle
            && self.idle_play.is_none()
            && self.hud_tinker.is_none()
            && now >= self.next_idle_play_at
            && now.duration_since(self.agg.last_activity) >= Duration::from_secs(30)
        {
            let hud_showing = self.config.show_rings && self.ui_raster.cached_hud().is_some();
            let roll: u8 = rand::thread_rng().gen_range(0..100);
            if !self.config.autonomous_idle_play {
                if roll < 30 && hud_showing {
                    self.start_hud_tinker(false, false);
                    self.next_idle_play_at = now + Duration::from_secs(48);
                } else if self.agg.is_perched() && roll < 65 {
                    self.stroll_target_x = None;
                    self.agg.activity = PetActivity::Playing;
                    self.agg.expression = Expression::WinkLaugh;
                    self.puppet.trigger_soft_bounce(-1.6);
                    self.idle_play = Some(IdlePlayState {
                        spot: IdlePlaySpot {
                            kind: IdlePlaySpotKind::WindowTop(self.perched_hwnd.unwrap_or(0)),
                            seat_x: 0,
                            seat_y: 0,
                        },
                        move_dir: 1.0,
                        glide_z_hwnd: None,
                        in_place_tea: false,
                        phase: IdlePlayPhase::Playing {
                            until: now + Duration::from_secs(7),
                        },
                    });
                } else {
                    self.stroll_target_x = None;
                    self.agg.activity = PetActivity::Playing;
                    self.agg.expression = Expression::Calm;
                    self.idle_play = Some(IdlePlayState {
                        spot: IdlePlaySpot {
                            kind: IdlePlaySpotKind::TaskbarEdge,
                            seat_x: 0,
                            seat_y: 0,
                        },
                        move_dir: 1.0,
                        glide_z_hwnd: None,
                        in_place_tea: true,
                        phase: IdlePlayPhase::Playing {
                            until: now + Duration::from_secs(7),
                        },
                    });
                }
            } else if roll < 25 {
                if roll < 12 && hud_showing {
                    self.start_hud_tinker(false, false);
                    self.next_idle_play_at = now + Duration::from_secs(48);
                } else {
                    self.stroll_target_x = None;
                    self.agg.activity = PetActivity::Playing;
                    self.agg.expression = Expression::Calm;
                    self.idle_play = Some(IdlePlayState {
                        spot: IdlePlaySpot {
                            kind: IdlePlaySpotKind::TaskbarEdge,
                            seat_x: 0,
                            seat_y: 0,
                        },
                        move_dir: 1.0,
                        glide_z_hwnd: None,
                        in_place_tea: true,
                        phase: IdlePlayPhase::Playing {
                            until: now + Duration::from_secs(7),
                        },
                    });
                }
            } else if let Some(win) = &self.window {
                if let Ok(wp) = win.outer_position() {
                    let sf = win.scale_factor() as f32;
                    let pet_sx = wp.x + (PET_ANCHOR_X * sf).round() as i32;
                    let seat_sy = wp.y + (PET_SEAT_Y * sf).round() as i32;
                    let headroom = self.headroom_px(sf);
                    let candidates: Vec<IdlePlaySpot> = self
                        .platform
                        .discover_idle_play_spots(
                            pet_sx,
                            seat_sy,
                            self.self_hwnd,
                            self.config.enable_window_perch,
                            headroom,
                        )
                        .into_iter()
                        .filter(|s| (s.seat_x - pet_sx).abs() + (s.seat_y - seat_sy).abs() >= 48)
                        .collect();

                    if !candidates.is_empty() {
                        let pick_idx = rand::thread_rng()
                            .gen_range(0..candidates.len())
                            .wrapping_add(self.idle_play_seq)
                            % candidates.len();
                        self.idle_play_seq = self.idle_play_seq.wrapping_add(1);
                        let spot = candidates[pick_idx];
                        let raw_wx = spot.seat_x - (PET_ANCHOR_X * sf).round() as i32;
                        let raw_wy = spot.seat_y - (PET_SEAT_Y * sf).round() as i32;
                        let (target_wx, target_wy) = self.clamp_window_pos(raw_wx, raw_wy, sf);
                        let dx_f = (target_wx - wp.x) as f32;
                        let dy_f = (target_wy - wp.y) as f32;
                        let dist = dx_f.hypot(dy_f) / sf.max(0.5);
                        let duration = (dist / 260.0).clamp(0.75, 1.65);
                        let move_dir = if dx_f.abs() > 8.0 { dx_f.signum() } else { 1.0 };

                        let prev_perched = self.perched_hwnd;
                        let glide_z_hwnd = match spot.kind {
                            IdlePlaySpotKind::WindowTop(hwnd)
                            | IdlePlaySpotKind::WindowButtons(hwnd)
                            | IdlePlaySpotKind::WindowTitle(hwnd) => Some(hwnd),
                            IdlePlaySpotKind::DesktopIconZone
                            | IdlePlaySpotKind::StartButton
                            | IdlePlaySpotKind::SystemTray
                            | IdlePlaySpotKind::TaskbarEdge => prev_perched,
                        };

                        self.stroll_target_x = None;
                        self.perched_hwnd = None;
                        self.last_perch_rect = None;
                        if let Some(zh) = glide_z_hwnd {
                            let bounds = Self::overlay_bounds_with_hud(
                                pet_sx,
                                seat_sy,
                                wp.x,
                                wp.y,
                                sf,
                                self.active_hud_rect(),
                            );
                            let _ = self.platform.sync_perch_z_order(self.self_hwnd, zh, bounds);
                        } else if matches!(spot.kind, IdlePlaySpotKind::DesktopIconZone) {
                            self.platform.set_always_on_top(self.self_hwnd, false);
                        } else {
                            self.platform
                                .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                        }
                        self.agg.posture = PetPosture::Grounded;
                        self.agg.activity = PetActivity::Strolling;
                        self.agg.expression = Expression::Smile;
                        self.idle_play = Some(IdlePlayState {
                            spot,
                            move_dir,
                            glide_z_hwnd,
                            in_place_tea: false,
                            phase: IdlePlayPhase::Gliding {
                                start_pos: [wp.x, wp.y],
                                target_pos: [target_wx, target_wy],
                                elapsed: 0.0,
                                duration,
                            },
                        });
                    } else {
                        self.next_idle_play_at = now + Duration::from_secs(45);
                    }
                }
            }
        }

        let mut occluded_now = false;
        let hud_rect_for_glide = self.active_hud_rect();
        let mut glide_z_sync: Option<(isize, ScreenRect)> = None;
        if let Some(play) = &mut self.idle_play {
            match &mut play.phase {
                IdlePlayPhase::Gliding {
                    start_pos,
                    target_pos,
                    elapsed,
                    duration,
                } => {
                    *elapsed += dt;
                    let u = (*elapsed / *duration).clamp(0.0, 1.0);
                    let smooth = u * u * (3.0 - 2.0 * u);
                    let jump_to_window = matches!(
                        play.spot.kind,
                        IdlePlaySpotKind::WindowTop(_)
                            | IdlePlaySpotKind::WindowButtons(_)
                            | IdlePlaySpotKind::WindowTitle(_)
                    );
                    if let Some(win) = &self.window {
                        let sf = win.scale_factor() as f32;
                        let arc_y = if jump_to_window {
                            -(u * std::f32::consts::PI).sin() * 32.0 * sf
                        } else {
                            0.0
                        };
                        let nx = (start_pos[0] as f32
                            + (target_pos[0] - start_pos[0]) as f32 * smooth)
                            .round() as i32;
                        let ny = (start_pos[1] as f32
                            + (target_pos[1] - start_pos[1]) as f32 * smooth
                            + arc_y)
                            .round() as i32;
                        let (cx, cy) = Self::clamp_pos_with(
                            self.platform.as_ref(),
                            self.config.pet_scale,
                            nx,
                            ny,
                            sf,
                        );
                        win.set_outer_position(PhysicalPosition::new(cx, cy));
                        if let Some(zh) = play.glide_z_hwnd {
                            let pet_sx_g = cx + (PET_ANCHOR_X * sf).round() as i32;
                            let seat_sy_g = cy + (PET_SEAT_Y * sf).round() as i32;
                            glide_z_sync = Some((
                                zh,
                                Self::overlay_bounds_with_hud(
                                    pet_sx_g,
                                    seat_sy_g,
                                    cx,
                                    cy,
                                    sf,
                                    hud_rect_for_glide,
                                ),
                            ));
                        }
                    }
                    self.drag_vx = ((target_pos[0] - start_pos[0]) as f32 / *duration) * 0.12;
                    if u >= 1.0 {
                        glide_z_sync = None;
                        let spot = play.spot;
                        let mut arrived_perch = false;
                        if let Some(hwnd) = match spot.kind {
                            IdlePlaySpotKind::WindowTop(h)
                            | IdlePlaySpotKind::WindowButtons(h)
                            | IdlePlaySpotKind::WindowTitle(h) => Some(h),
                            _ => None,
                        } {
                            if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                                self.perched_hwnd = Some(hwnd);
                                self.last_perch_rect = Some(rect);
                                self.perch_rel_x = (spot.seat_x - rect.left)
                                    .clamp(48, (rect.width() - 48).max(48));
                                self.perch_anchor_x = self.perch_rel_x;
                                self.stroll_rel_x_f = self.perch_rel_x as f32;
                                self.agg.posture = PetPosture::PerchedWindow;
                                let (win_x, win_y, sf) = self
                                    .window
                                    .as_ref()
                                    .and_then(|w| {
                                        w.outer_position()
                                            .ok()
                                            .map(|p| (p.x, p.y, w.scale_factor() as f32))
                                    })
                                    .unwrap_or((0, 0, 1.0));
                                let bounds = Self::overlay_bounds_with_hud(
                                    rect.left + self.perch_rel_x,
                                    rect.top,
                                    win_x,
                                    win_y,
                                    sf,
                                    hud_rect_for_glide,
                                );
                                occluded_now = self.platform
                                    .sync_perch_z_order(self.self_hwnd, hwnd, bounds);
                                arrived_perch = true;
                            }
                        }
                        if !arrived_perch {
                            self.agg.posture = PetPosture::CornerRest;
                            let top_flag = if matches!(spot.kind, IdlePlaySpotKind::DesktopIconZone) {
                                false
                            } else {
                                self.config.always_on_top
                            };
                            self.platform.set_always_on_top(self.self_hwnd, top_flag);
                        }
                        self.agg.activity = PetActivity::Playing;
                        self.agg.expression = match spot.kind {
                            IdlePlaySpotKind::WindowButtons(_) => Expression::Jitome,
                            IdlePlaySpotKind::WindowTitle(_) => Expression::Starry,
                            _ => Expression::WinkLaugh,
                        };
                        self.puppet.trigger_soft_bounce(if arrived_perch { -2.0 } else { -1.8 });
                        play.phase = IdlePlayPhase::Playing {
                            until: now + Duration::from_secs(7),
                        };
                    }
                }
                IdlePlayPhase::Playing { until } => {
                    if now >= *until {
                        self.idle_play = None;
                        self.agg.activity = PetActivity::Idle;
                        self.agg.expression = Expression::Smile;
                        self.next_idle_play_at = now + Duration::from_secs(52);
                        if !self.agg.is_perched() {
                            self.platform
                                .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                        }
                    }
                }
            }
        }
        if let Some((zh, bounds)) = glide_z_sync {
            occluded_now = self.platform.sync_perch_z_order(self.self_hwnd, zh, bounds);
        }

        // Optional: follow foreground active window if user opted in (paused in Stay-Put mode)
        if self.config.follow_active_window
            && self.config.autonomous_idle_play
            && self.config.enable_window_perch
            && !self.drag_active
            && !self.menu_open
            && now.duration_since(self.last_active_follow_scan) > Duration::from_millis(1500)
        {
            self.last_active_follow_scan = now;
            let headroom = self
                .window
                .as_ref()
                .map(|w| self.headroom_px(w.scale_factor() as f32))
                .unwrap_or(224);
            if let Some(target) = self
                .platform
                .foreground_perch_candidate(self.self_hwnd, headroom)
            {
                if target.rect.width() >= 220 && self.perched_hwnd != Some(target.hwnd_raw) {
                    self.perched_hwnd = Some(target.hwnd_raw);
                    self.last_perch_rect = Some(target.rect);
                    self.perch_rel_x = (target.rect.width() * 3 / 4).clamp(72, target.rect.width() - 72);
                    self.perch_anchor_x = self.perch_rel_x;
                    self.stroll_rel_x_f = self.perch_rel_x as f32;
                    self.stroll_target_x = None;
                    self.agg.posture = PetPosture::PerchedWindow;
                    let sf = self
                        .window
                        .as_ref()
                        .map(|w| w.scale_factor() as f32)
                        .unwrap_or(1.0);
                    let bounds = Self::pet_screen_bounds(
                        target.rect.left + self.perch_rel_x,
                        target.rect.top,
                        sf,
                    );
                    occluded_now = self.platform
                        .sync_perch_z_order(self.self_hwnd, target.hwnd_raw, bounds);
                    self.puppet.trigger_bounce(-2.0);
                }
            }
        }

        // Keep perched pet locked onto its target window top edge + shake detection + gentle stroll
        if self.agg.is_perched() && !self.drag_active {
            if let Some(hwnd) = self.perched_hwnd {
                if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                    if let Some(prev) = self.last_perch_rect {
                        let move_delta = (rect.left - prev.left).abs() + (rect.top - prev.top).abs();
                        if move_delta > 22 && now >= self.shake_cooldown_until {
                            self.shake_energy += move_delta as f32;
                            if self.shake_energy > 95.0 {
                                self.shake_energy = 0.0;
                                self.shake_cooldown_until = now + Duration::from_secs(6);
                                self.stroll_target_x = None;
                                let ev = self.agg.record_window_shake();
                                self.puppet.trigger_bounce(-3.2);
                                self.speak(&ev, true);
                            }
                        } else {
                            self.shake_energy = (self.shake_energy - dt * 120.0).max(0.0);
                        }
                    }
                    self.last_perch_rect = Some(rect);

                    // Occasional gentle stroll along a wide perched window
                    // (strictly bounded within +-36px around perch_anchor_x when Stay-Put is active)
                    let min_window_w = if self.config.autonomous_idle_play {
                        360
                    } else {
                        220
                    };
                    if self.agg.activity == PetActivity::Idle
                        && !self.menu_open
                        && now >= self.stroll_next_at
                        && now.duration_since(self.agg.last_activity) >= Duration::from_secs(18)
                        && rect.width() >= min_window_w
                    {
                        let (min_rel, max_rel, step_px) = if self.config.autonomous_idle_play {
                            (76, (rect.width() - 76).max(76), 64)
                        } else {
                            let wmax = (rect.width() - 76).max(76);
                            let lo = (self.perch_anchor_x - 36).clamp(76, wmax);
                            let hi = (self.perch_anchor_x + 36).clamp(lo, wmax);
                            (lo, hi, 28)
                        };
                        let mut tgt = self.perch_rel_x + self.stroll_dir * step_px;
                        if tgt < min_rel || tgt > max_rel {
                            self.stroll_dir = -self.stroll_dir;
                            tgt = (self.perch_rel_x + self.stroll_dir * step_px)
                                .clamp(min_rel, max_rel);
                        }
                        if (tgt - self.perch_rel_x).abs() >= 12 {
                            self.stroll_rel_x_f = self.perch_rel_x as f32;
                            self.stroll_target_x = Some(tgt as f32);
                            self.agg.activity = PetActivity::Strolling;
                        } else {
                            self.stroll_next_at = now + Duration::from_secs(36);
                        }
                    }

                    if let Some(tgt) = self.stroll_target_x {
                        if self.agg.activity == PetActivity::Strolling {
                            let diff = tgt - self.stroll_rel_x_f;
                            let step = 28.0 * dt;
                            if diff.abs() <= step.max(1.5) {
                                self.stroll_rel_x_f = tgt;
                                self.perch_rel_x = tgt.round() as i32;
                                self.stroll_target_x = None;
                                self.agg.activity = PetActivity::Idle;
                                self.stroll_next_at = now + Duration::from_secs(44);
                            } else {
                                self.stroll_rel_x_f += diff.signum() * step;
                                self.perch_rel_x = self.stroll_rel_x_f.round() as i32;
                            }
                        } else {
                            self.stroll_target_x = None;
                        }
                    }

                    let (win_x, win_y, pet_sx_now, sf_now) = if let Some(win) = &self.window {
                        let sf = win.scale_factor() as f32;
                        let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                        let seat_y_phys = (PET_SEAT_Y * sf).round() as i32;
                        let clamped_x = (rect.left + self.perch_rel_x)
                            .clamp(rect.left + 48, (rect.right - 48).max(rect.left + 48));
                        let raw_wx = clamped_x - pet_x_phys;
                        let raw_wy = rect.top - seat_y_phys;
                        let (target_wx, target_wy) = self.clamp_window_pos(raw_wx, raw_wy, sf);
                        if let Ok(cur) = win.outer_position() {
                            if (cur.x - target_wx).abs() > 1 || (cur.y - target_wy).abs() > 1 {
                                win.set_outer_position(PhysicalPosition::new(target_wx, target_wy));
                            }
                        }
                        (target_wx, target_wy, target_wx + pet_x_phys, sf)
                    } else {
                        (0, 0, rect.left + self.perch_rel_x, 1.0)
                    };
                    let bounds = Self::overlay_bounds_with_hud(
                        pet_sx_now,
                        rect.top,
                        win_x,
                        win_y,
                        sf_now,
                        self.active_hud_rect(),
                    );
                    occluded_now = self.platform
                        .sync_perch_z_order(self.self_hwnd, hwnd, bounds);
                } else {
                    self.start_window_fall(now);
                }
            }
        }

        self.fully_occluded = occluded_now && !self.drag_active && self.window_fall.is_none();
        if self.fully_occluded {
            if self.last_hittest {
                self.last_hittest = false;
                if let Some(win) = &self.window {
                    let _ = win.set_cursor_hittest(false);
                }
            }
            return;
        }

        // Prepare HUD before computing layout so PushHud & layout coordinate seamlessly
        if self.config.show_rings {
            self.ui_raster.prepare_hud(
                &self.transcript.metrics,
                &self.last_quota,
                self.hud_expanded,
            );
        }
        let (hud_w, hud_h) = self
            .ui_raster
            .cached_hud()
            .map(|pm| (pm.logical_w, pm.logical_h))
            .unwrap_or((HUD_W, 82.0));

        // Multi-monitor layout calculation using pet anchor's active monitor
        let (_win_px_x, win_px_y, pet_sx, seat_sy, sf) = if let Some(win) = &self.window {
            let sf = win.scale_factor() as f32;
            let wp = win.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
            (
                wp.x,
                wp.y,
                wp.x + (PET_ANCHOR_X * sf).round() as i32,
                wp.y + (PET_SEAT_Y * sf).round() as i32,
                sf,
            )
        } else {
            (0, 0, PET_ANCHOR_X as i32, PET_SEAT_Y as i32, 1.0)
        };
        let mon = self.platform.monitor_bounds_for_point(pet_sx, seat_sy);

        // Update 5h HUD-tinker easter egg & working prop cycle
        if let Some(tinker) = &self.hud_tinker {
            if now >= tinker.until {
                self.hud_tinker = None;
                if self.agg.activity == PetActivity::Playing {
                    self.agg.activity = PetActivity::Idle;
                    self.agg.expression = Expression::Smile;
                    self.agg.activity_until = None;
                }
                self.next_idle_play_at = now + Duration::from_secs(42);
            } else if tinker.intense
                && tinker.until.saturating_duration_since(now) <= Duration::from_millis(1200)
            {
                self.agg.expression = Expression::Starry;
            }
        }
        if self.agg.activity == PetActivity::Working {
            self.work_variant_clock += dt;
            if self.work_variant_clock >= 8.5 {
                self.work_variant_clock -= 8.5;
                self.work_variant_idx = (self.work_variant_idx + 1) % 3;
            }
        } else {
            self.work_variant_clock = 0.0;
        }

        // Determine active movement/fall/interaction motion + synchronized Push-HUD / Tinker-HUD displacement
        let hud_visible = self.config.show_rings && self.ui_raster.cached_hud().is_some();
        let active_move_dir: Option<f32> = if let Some(play) = &self.idle_play {
            match play.phase {
                IdlePlayPhase::Gliding { .. } => Some(play.move_dir),
                IdlePlayPhase::Playing { .. } => None,
            }
        } else if self.agg.activity == PetActivity::Strolling {
            self.stroll_target_x
                .map(|tgt| if tgt >= self.stroll_rel_x_f { 1.0 } else { -1.0 })
        } else {
            None
        };

        let mut hud_offset = [0.0f32, 0.0f32];
        let mut motion_style = if let Some(fall) = &self.window_fall {
            match fall.phase {
                WindowFallPhase::Startled { .. } => MotionStyle::WindowDropStartled,
                WindowFallPhase::Gliding { drift_dir, .. } => {
                    MotionStyle::WindowDropGlide { drift_dir }
                }
            }
        } else if let Some(tinker) = &self.hud_tinker {
            let t = now.duration_since(tinker.started_at).as_secs_f32();
            let tap = (t * 9.5).sin();
            let amp = if tinker.intense { 5.5 } else { 3.0 };
            hud_offset = [tinker.hud_side * tap * amp, -tap.abs() * (amp * 0.6)];
            MotionStyle::TinkerHud {
                hud_side: tinker.hud_side,
                intense: tinker.intense,
            }
        } else if let Some(play) = &self.idle_play {
            match play.phase {
                IdlePlayPhase::Gliding { .. } => MotionStyle::Walk { dir: play.move_dir },
                IdlePlayPhase::Playing { .. } => {
                    if play.in_place_tea {
                        MotionStyle::PlayTeaBreak
                    } else {
                        match play.spot.kind {
                            IdlePlaySpotKind::DesktopIconZone => MotionStyle::PlayIcon,
                            IdlePlaySpotKind::StartButton => MotionStyle::PlayStartMenu,
                            IdlePlaySpotKind::SystemTray => MotionStyle::PlayTray,
                            IdlePlaySpotKind::TaskbarEdge | IdlePlaySpotKind::WindowTop(_) => {
                                MotionStyle::PlayDangle
                            }
                            IdlePlaySpotKind::WindowButtons(_) => MotionStyle::PlayWindowButtons,
                            IdlePlaySpotKind::WindowTitle(_) => MotionStyle::PlayWindowTitle,
                        }
                    }
                }
            }
        } else if let Some(dir) = active_move_dir {
            MotionStyle::Walk { dir }
        } else if self.agg.activity == PetActivity::Working {
            let variant = match self.work_variant_idx % 3 {
                0 => WorkVariant::OrbitFocus,
                1 => WorkVariant::HologramPad,
                _ => WorkVariant::InspectCode,
            };
            MotionStyle::WorkAction { variant }
        } else {
            MotionStyle::None
        };

        if let Some(move_dir) = active_move_dir {
            if hud_visible {
                let base_layout = compute_ui_layout(
                    pet_sx,
                    mon.left,
                    mon.right,
                    sf,
                    hud_w,
                    hud_h,
                    self.transcript.metrics.has_data,
                    self.last_quota.available,
                    None,
                    [0.0, 0.0],
                );
                let hud_side = if base_layout.hud_rect.x + base_layout.hud_rect.w * 0.5 >= PET_ANCHOR_X {
                    1.0
                } else {
                    -1.0
                };
                let pulse = (self.motion_clock * 7.5).sin().max(0.0);
                if move_dir * hud_side > 0.0 {
                    hud_offset = [hud_side * (-14.0 + pulse * 3.5), -(pulse * 1.4)];
                    motion_style = MotionStyle::PushHud {
                        push_side: hud_side,
                        move_dir,
                    };
                } else {
                    hud_offset = [-hud_side * 12.0 + move_dir * pulse * 4.5, -(pulse * 1.6)];
                    motion_style = MotionStyle::PullHud { hud_side, move_dir };
                }
            }
        }

        // Cursor tracking + animation tick
        let local_cursor = self.local_cursor_pos();
        let cursor_rel = local_cursor
            .map(|c| [c[0] - PET_ANCHOR_X, c[1] - (PET_SEAT_Y - 120.0)])
            .unwrap_or([0.0, 0.0]);

        let active_expr = match motion_style {
            MotionStyle::PushHud { .. } | MotionStyle::PullHud { .. } => Expression::Pout,
            _ => self.agg.expression,
        };
        self.puppet.update(
            dt,
            self.agg.posture,
            self.agg.activity,
            active_expr,
            motion_style,
            cursor_rel,
            self.drag_vx,
            &self.assets,
            self.config.pet_scale,
        );
        self.drag_vx *= 0.82;

        let mut layout = compute_ui_layout(
            pet_sx,
            mon.left,
            mon.right,
            sf,
            hud_w,
            hud_h,
            self.transcript.metrics.has_data,
            self.last_quota.available,
            None,
            hud_offset,
        );

        if hud_visible {
            let target_xy = [layout.hud_rect.x, layout.hud_rect.y];
            let (vx, vy, still_moving) = if let Some([cur_x, cur_y]) = self.hud_visual_pos {
                let dx = target_xy[0] - cur_x;
                let dy = target_xy[1] - cur_y;
                let dist = dx.hypot(dy);
                let alpha = 1.0 - (-dt * 10.5).exp();
                let nx = cur_x + dx * alpha;
                let ny = cur_y + dy * alpha;
                let arc_y = if dx.abs() > 24.0 {
                    -((dx.abs() / 220.0).min(1.0)) * 18.0
                } else {
                    0.0
                };
                self.hud_visual_pos = Some([nx, ny]);
                (nx, ny + arc_y, dist > 0.8)
            } else {
                self.hud_visual_pos = Some(target_xy);
                (target_xy[0], target_xy[1], false)
            };
            self.hud_animating = still_moving;
            layout.reposition_hud(
                vx,
                vy,
                self.transcript.metrics.has_data,
                self.last_quota.available,
            );
        } else {
            self.hud_visual_pos = None;
            self.hud_animating = false;
        }
        self.last_layout = layout;

        let perch_hint_rect = if self.drag_active && self.drag_moved {
            if let Some((target, locked)) = self.drag_perch_preview {
                self.ui_raster.prepare_perch_hint(locked);
                self.ui_raster.cached_perch_hint().map(|pm| {
                    let hx = (PET_ANCHOR_X - pm.logical_w * 0.5)
                        .clamp(6.0, WINDOW_W as f32 - 6.0 - pm.logical_w);
                    let edge_local_y = (target.rect.top - win_px_y) as f32 / sf.max(0.5);
                    let hy = (edge_local_y - 18.0).clamp(8.0, WINDOW_H as f32 - pm.logical_h - 4.0);
                    RectF {
                        x: hx,
                        y: hy,
                        w: pm.logical_w,
                        h: pm.logical_h,
                    }
                })
            } else {
                None
            }
        } else {
            None
        };

        let bubble_rect = if let Some(b) = &self.bubble {
            self.ui_raster.prepare_bubble(&b.text, layout.side);
            self.ui_raster.cached_bubble().map(|pm| {
                compute_bubble_rect(
                    pet_sx,
                    mon.left,
                    mon.right,
                    sf,
                    layout.side,
                    pm.logical_w,
                    pm.logical_h,
                )
            })
        } else {
            None
        };
        self.last_bubble_rect = bubble_rect;

        // Per-pixel hit testing + headpat wiggle + hover state
        let mut is_hit = self.drag_active;
        let mut new_hover = None;
        if let Some([lx, ly]) = local_cursor {
            if lx >= 0.0 && ly >= 0.0 && lx <= WINDOW_W as f32 && ly <= WINDOW_H as f32 {
                let pet_zone = self.puppet.hit_test(&self.assets, lx, ly);
                if pet_zone == PetHitZone::Head
                    && !self.drag_active
                    && !self.agg.is_sleeping()
                    && self.headpat_detector.feed(lx, now)
                {
                    self.cancel_idle_play(now);
                    let ev = self.agg.record_headpat();
                    self.puppet.trigger_headpat();
                    self.speak(&ev, true);
                }

                if self.menu_open {
                    new_hover = OverlayUiRasterizer::menu_hit_test(layout.menu_rect, lx, ly);
                }
                let in_bubble = bubble_rect.map(|r| r.contains(lx, ly)).unwrap_or(false);
                let in_hud = self.config.show_rings
                    && self.ui_raster.cached_hud().is_some()
                    && layout.hud_rect.contains(lx, ly);

                if pet_zone != PetHitZone::None || new_hover.is_some() || in_bubble || in_hud {
                    is_hit = true;
                }
            }
        }
        self.hovered_action = new_hover;

        if is_hit != self.last_hittest {
            self.last_hittest = is_hit;
            if let Some(win) = &self.window {
                let _ = win.set_cursor_hittest(is_hit);
            }
        }

        if self.menu_open {
            self.ui_raster.prepare_menu(
                self.hovered_action,
                !self.config.autonomous_idle_play,
                self.config.show_rings,
                self.agg.is_sleeping(),
            );
        }

        let bubble_state = self.bubble.as_ref().and_then(|b| {
            let age = now.duration_since(b.shown_at).as_secs_f32();
            let rem = b.expires_at.saturating_duration_since(now).as_secs_f32();
            let alpha = (age / 0.16).min(1.0).min((rem / 0.4).min(1.0));
            let rect = bubble_rect?;
            let pm = self.ui_raster.cached_bubble()?;
            Some((rect, pm, alpha))
        });

        let show_hud = self.config.show_rings && self.ui_raster.cached_hud().is_some();
        let perch_hint = perch_hint_rect.and_then(|r| {
            self.ui_raster
                .cached_perch_hint()
                .map(|pm| (r, pm, 1.0f32))
        });

        if let Some(renderer) = &mut self.renderer {
            renderer.render(FrameOverlayState {
                quads: self.puppet.draw_quads(),
                particles: &self.puppet.particles,
                layout,
                show_hud,
                has_ctx: self.transcript.metrics.has_data,
                ctx_pct: self.agg.ctx_pct,
                cache_hit_pct: self.agg.cache_hit_pct,
                has_quota: self.last_quota.available,
                quota_pct: self.agg.quota_pct,
                theme: *self.ui_raster.theme(),
                bubble: bubble_state,
                menu: self.menu_open.then(|| self.ui_raster.cached_menu()).flatten(),
                hud: show_hud.then(|| self.ui_raster.cached_hud()).flatten(),
                perch_hint,
            });
        }
    }
}

impl ApplicationHandler<AppEvent> for DaemonApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("gemini-chan")
            .with_inner_size(LogicalSize::new(WINDOW_W, WINDOW_H))
            .with_transparent(true)
            .with_decorations(false)
            .with_resizable(false)
            .with_skip_taskbar(true)
            .with_no_redirection_bitmap(true);
        if self.config.always_on_top {
            attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                tracing::error!("Failed to create overlay window: {e}");
                event_loop.exit();
                return;
            }
        };

        if let Ok(handle) = window.window_handle() {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                self.self_hwnd = h.hwnd.get();
                self.platform.apply_overlay_styles(self.self_hwnd);
                self.platform
                    .set_always_on_top(self.self_hwnd, self.config.always_on_top);
            }
        }

        let mut renderer = match WgpuRenderer::new(
            Arc::clone(&window),
            [WINDOW_W as f32, WINDOW_H as f32],
        ) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("Failed to initialize wgpu renderer: {e}");
                event_loop.exit();
                return;
            }
        };

        renderer.upload_character_pack(&self.assets.textures);
        self.assets.release_cpu_rgba();

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.snap_to_corner(true);
        self.speak("SessionStart", true);

        let proxy = self.proxy.clone();
        self.quota.maybe_refresh(true, move |q| {
            let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Hook(payload) => self.handle_hook(payload),
            AppEvent::TranscriptChanged => {
                let (m_opt, evs) = self.transcript.poll_incremental_events();
                if let Some(m) = m_opt {
                    self.agg.update_metrics(&m);
                }
                if !evs.is_empty() {
                    self.handle_transcript_events(evs);
                }
            }
            AppEvent::QuotaUpdated(q) => {
                self.quota.mark_finished();
                let refreshed_5h = match (self.last_quota.gemini_5h, q.gemini_5h) {
                    (Some(prev), Some(curr)) => {
                        ((curr - prev) >= 0.15 && curr >= 0.90)
                            || (prev <= 0.60 && curr >= prev + 0.25)
                    }
                    _ => false,
                };
                self.last_quota = q.clone();
                self.agg.update_quota(&q);
                if refreshed_5h {
                    self.start_hud_tinker(true, true);
                }
            }
            AppEvent::TrayClick => {
                self.visible = true;
                if let Some(w) = &self.window {
                    w.set_visible(true);
                }
                self.speak("UserClick", true);
            }
            AppEvent::TrayMenu(action) => self.handle_tray_action(action, event_loop),
        }
        self.bump_redraw_now();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(sz) => {
                if let (Some(r), Some(w)) = (&mut self.renderer, &self.window) {
                    let sf = w.scale_factor() as f32;
                    r.resize(
                        sz.width,
                        sz.height,
                        [sz.width as f32 / sf, sz.height as f32 / sf],
                    );
                }
                self.bump_redraw_now();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.bump_redraw_now();
                let local = self.local_cursor_pos();
                match state {
                    ElementState::Pressed => {
                        if let Some([lx, ly]) = local {
                            if self.menu_open {
                                if let Some(act) =
                                    OverlayUiRasterizer::menu_hit_test(self.last_layout.menu_rect, lx, ly)
                                {
                                    self.handle_quick_action(act);
                                    return;
                                }
                            }
                            if self.last_bubble_rect.map(|r| r.contains(lx, ly)).unwrap_or(false) {
                                self.bubble = None;
                                return;
                            }
                            if self.config.show_rings
                                && self.ui_raster.cached_hud().is_some()
                                && self.last_layout.hud_rect.contains(lx, ly)
                            {
                                self.hud_expanded = !self.hud_expanded;
                                return;
                            }
                            let zone = self.puppet.hit_test(&self.assets, lx, ly);
                            if zone != PetHitZone::None {
                                self.pressed_zone = zone;
                                if let (Some(c), Some(w)) =
                                    (self.platform.cursor_pos(), &self.window)
                                {
                                    if let Ok(wp) = w.outer_position() {
                                        self.drag_active = true;
                                        self.drag_moved = false;
                                        self.drag_announced = false;
                                        self.drag_start_cursor = c;
                                        self.drag_last_cursor_x = c[0];
                                        self.drag_start_win = [wp.x, wp.y];
                                    }
                                }
                            }
                        }
                    }
                    ElementState::Released => {
                        if self.drag_active {
                            self.drag_active = false;
                            let preview = self.drag_perch_preview.take();
                            let clicked_zone = self.pressed_zone;
                            self.pressed_zone = PetHitZone::None;
                            if !self.drag_moved {
                                if self.agg.is_sleeping() {
                                    self.handle_quick_action(QuickAction::ToggleSleep);
                                } else if clicked_zone == PetHitZone::Tail {
                                    self.menu_open = false;
                                    self.cancel_idle_play(Instant::now());
                                    let ev = self.agg.record_tail_poke();
                                    self.puppet.trigger_tail_poke();
                                    self.speak(&ev, true);
                                } else {
                                    self.menu_open = !self.menu_open;
                                    if self.menu_open {
                                        let now = Instant::now();
                                        self.cancel_idle_play(now);
                                        self.agg.last_activity = now;
                                        self.puppet.trigger_bounce(-1.9);
                                        self.speak("UserClick", true);
                                    } else {
                                        self.puppet.trigger_bounce(-1.1);
                                    }
                                }
                            } else {
                                // Drop: check window top-edge perch (prefer preview target if still valid)
                                let mut snapped = false;
                                if self.config.enable_window_perch {
                                    if let Some(win) = &self.window {
                                        if let Ok(wp) = win.outer_position() {
                                            let sf = win.scale_factor() as f32;
                                            let pet_sx = wp.x + (PET_ANCHOR_X * sf).round() as i32;
                                            let seat_sy = wp.y + (PET_SEAT_Y * sf).round() as i32;
                                            let headroom = self.headroom_px(sf);
                                            let found = self
                                                .platform
                                                .find_perch_candidate(
                                                    pet_sx,
                                                    seat_sy,
                                                    self.self_hwnd,
                                                    headroom,
                                                )
                                                .or_else(|| {
                                                    preview.and_then(|(t, _)| {
                                                        self.platform
                                                            .tracked_window_rect(t.hwnd_raw)
                                                            .map(|rect| PerchTarget {
                                                                hwnd_raw: t.hwnd_raw,
                                                                rect,
                                                            })
                                                    })
                                                });
                                            if let Some(target) = found {
                                                self.perched_hwnd = Some(target.hwnd_raw);
                                                self.last_perch_rect = Some(target.rect);
                                                self.perch_rel_x = (pet_sx - target.rect.left)
                                                    .clamp(48, (target.rect.width() - 48).max(48));
                                                self.perch_anchor_x = self.perch_rel_x;
                                                self.stroll_rel_x_f = self.perch_rel_x as f32;
                                                self.stroll_target_x = None;
                                                self.agg.posture = PetPosture::PerchedWindow;
                                                self.agg.activity = PetActivity::Idle;
                                                self.agg.expression = Expression::Smile;
                                                self.agg.last_activity = Instant::now();
                                                let raw_y = target.rect.top
                                                    - (PET_SEAT_Y * sf).round() as i32;
                                                let (cx, cy) = self.clamp_window_pos(wp.x, raw_y, sf);
                                                win.set_outer_position(PhysicalPosition::new(cx, cy));
                                                let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                                                let bounds = Self::overlay_bounds_with_hud(
                                                    cx + pet_x_phys,
                                                    target.rect.top,
                                                    cx,
                                                    cy,
                                                    sf,
                                                    self.active_hud_rect(),
                                                );
                                                let _ = self.platform.sync_perch_z_order(
                                                    self.self_hwnd,
                                                    target.hwnd_raw,
                                                    bounds,
                                                );
                                                self.puppet.trigger_bounce(-2.5);
                                                self.puppet.trigger_perch_sparkle();
                                                self.speak("PerchLand", true);
                                                snapped = true;
                                            }
                                        }
                                    }
                                }
                                if !snapped {
                                    self.perched_hwnd = None;
                                    self.last_perch_rect = None;
                                    self.stroll_target_x = None;
                                    self.agg.posture = PetPosture::Grounded;
                                    self.agg.activity = PetActivity::Idle;
                                    self.agg.expression = Expression::Smile;
                                    self.agg.last_activity = Instant::now();
                                    self.platform
                                        .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                                    self.puppet.trigger_bounce(-2.0);
                                    if let Some(win) = &self.window {
                                        if let Ok(wp) = win.outer_position() {
                                            let sf = win.scale_factor() as f32;
                                            let pet_sx = wp.x + (PET_ANCHOR_X * sf).round() as i32;
                                            let seat_sy = wp.y + (PET_SEAT_Y * sf).round() as i32;
                                            let wa = self
                                                .platform
                                                .monitor_work_area_for_point(pet_sx, seat_sy);
                                            let target_y = if seat_sy >= wa.bottom - 55 {
                                                self.agg.posture = PetPosture::CornerRest;
                                                wa.bottom - (PET_SEAT_Y * sf).round() as i32 - 4
                                            } else {
                                                wp.y
                                            };
                                            let (cx, cy) = self.clamp_window_pos(wp.x, target_y, sf);
                                            win.set_outer_position(PhysicalPosition::new(cx, cy));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } => {
                self.bump_redraw_now();
                self.menu_open = false;
                self.cancel_idle_play(Instant::now());
                self.speak("UserClick", true);
            }
            WindowEvent::CursorMoved { .. } => {
                if self.drag_active {
                    if let Some(c) = self.platform.cursor_pos() {
                        let dx = c[0] - self.drag_start_cursor[0];
                        let dy = c[1] - self.drag_start_cursor[1];
                        if dx.abs() > 5 || dy.abs() > 5 {
                            self.drag_moved = true;
                            self.menu_open = false;
                            self.cancel_idle_play(Instant::now());
                            self.perched_hwnd = None;
                            self.last_perch_rect = None;
                            self.platform
                                .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                            self.agg.posture = PetPosture::Dragged;
                            self.agg.activity = PetActivity::Idle;
                            self.agg.expression = Expression::Pout;
                            if !self.drag_announced {
                                self.drag_announced = true;
                                self.speak("UserDrag", true);
                            }
                        }
                        if self.drag_moved {
                            let step_dx = (c[0] - self.drag_last_cursor_x) as f32;
                            self.drag_last_cursor_x = c[0];
                            self.drag_vx = step_dx * 60.0;
                            self.puppet.trigger_drag_velocity(self.drag_vx);

                            let raw_wx = self.drag_start_win[0] + dx;
                            let mut final_wy = self.drag_start_win[1] + dy;
                            let mut new_preview: Option<(PerchTarget, bool)> = None;
                            if self.config.enable_window_perch {
                                let sf = self
                                    .window
                                    .as_ref()
                                    .map(|w| w.scale_factor() as f32)
                                    .unwrap_or(1.0);
                                let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                                let seat_y_phys = (PET_SEAT_Y * sf).round() as i32;
                                let raw_pet_sx = raw_wx + pet_x_phys;
                                let raw_seat_sy = final_wy + seat_y_phys;
                                let headroom = Self::headroom_for(self.config.pet_scale, sf);
                                if let Some(target) = self.platform.find_perch_candidate(
                                    raw_pet_sx,
                                    raw_seat_sy,
                                    self.self_hwnd,
                                    headroom,
                                ) {
                                    let dy_err = target.rect.top - raw_seat_sy;
                                    let locked = dy_err.abs() <= 28;
                                    final_wy = if locked {
                                        target.rect.top - seat_y_phys
                                    } else {
                                        final_wy + (dy_err as f32 * 0.38).round() as i32
                                    };
                                    new_preview = Some((target, locked));
                                }
                            }
                            let prev_locked = self.drag_perch_preview.map(|(_, l)| l);
                            let now_locked = new_preview.map(|(_, l)| l);
                            if new_preview.is_some()
                                && (prev_locked.is_none() || (prev_locked == Some(false) && now_locked == Some(true)))
                            {
                                self.puppet.trigger_perch_sparkle();
                                self.puppet.trigger_bounce(-0.85);
                            }
                            self.drag_perch_preview = new_preview;
                            self.agg.expression = match now_locked {
                                Some(true) => Expression::WinkLaugh,
                                Some(false) => Expression::Smile,
                                None => Expression::Pout,
                            };

                            if let Some(w) = &self.window {
                                w.set_outer_position(PhysicalPosition::new(raw_wx, final_wy));
                            }
                            if Instant::now().duration_since(self.last_frame)
                                >= Duration::from_millis(14)
                            {
                                self.bump_redraw_now();
                            }
                        }
                    }
                } else if self.menu_open
                    && Instant::now().duration_since(self.last_frame) >= Duration::from_millis(14)
                {
                    self.bump_redraw_now();
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw_scheduled = false;
                if self.visible {
                    self.update_and_render();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.visible {
            self.redraw_scheduled = false;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        let now = Instant::now();
        let interval = self.target_frame_interval(now);
        if self.redraw_scheduled && now < self.next_frame_at {
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame_at));
            return;
        }
        if now >= self.next_frame_at {
            self.next_frame_at = now + interval;
            self.redraw_scheduled = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame_at));
        } else {
            let capped = now + interval;
            if capped < self.next_frame_at {
                self.next_frame_at = capped;
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame_at));
        }
    }
}

fn start_transcript_watcher(
    path: Option<&Path>,
    proxy: EventLoopProxy<AppEvent>,
) -> Option<RecommendedWatcher> {
    let target = path?.to_path_buf();
    let dir = target.parent()?.to_path_buf();
    let file_name = target.file_name()?.to_os_string();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_))
                && ev
                    .paths
                    .iter()
                    .any(|p| p.file_name() == Some(file_name.as_os_str()))
            {
                let _ = proxy.send_event(AppEvent::TranscriptChanged);
            }
        }
    })
    .ok()?;
    watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}
