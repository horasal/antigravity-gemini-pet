pub mod tray;

use crate::config::{AppConfig, HudDisplayMode, OutfitSetting};
use crate::daemon::tray::{TrayAction, TrayHandle, init_tray};
use crate::dialogue::{DialogueEngine, PendingUtterance, SpeechGesture, classify_speech_gesture};
use crate::hook::{HookEventKind, HookPayload};
use crate::i18n::{self, Lang, LangSetting};
use crate::ipc::server::{PipeServerGuard, start_pipe_server};
use crate::pack_source::PackSource;
use crate::platform::{
    DesktopPlatform, FocusResult, IdlePlaySpot, IdlePlaySpotKind, PerchTarget, ScreenRect,
    SideEdge, SidePerchTarget, default_platform,
};
use crate::puppet::controller::{
    CutoutMoodInput, MotionStyle, ParticleKind, PuppetController, WorkVariant,
};
use crate::puppet::mesh_rig::MeshBehaviorInput;
use crate::puppet::{PET_ANCHOR_X, PET_SEAT_Y, PetHitZone, PuppetAssets, WINDOW_H, WINDOW_W};
use crate::render::overlay_ui::{
    HUD_W, OverlayUiRasterizer, QuickAction, RectF, UiLayoutRects, UiSide, compute_bubble_rect,
    compute_ui_layout,
};
use crate::render::{FrameOverlayState, WgpuRenderer};
use crate::rig_schema::{PackManifest, discover_packs_in, load_pack_manifest, resolve_rig_rel};
use crate::state::{
    Expression, FactAggregator, PetActivity, PetPosture, StopOutcome, classify_stop_outcome,
    festival_for, is_friday_evening, is_winter_season, time_slot_for,
};
use chrono::{DateTime, Local, Timelike, Utc};
use crate::telemetry::quota::{QuotaStatus, QuotaTracker};
use crate::telemetry::transcript::{
    BrainScan, LiveStatusKind, RunPhase, SessionPollUpdate, SessionRegistry, TranscriptEvent,
    TranscriptMetrics, canonical_session_key_from_path, normalize_session_path, scan_brain_sessions,
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rand::Rng;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId, WindowLevel};

const IDLE_SLEEP_SECS: f32 = 240.0;
const CLICK_THROUGH_SECS: u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BubblePolicy {
    Normal,
    BypassMute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BubbleCategory {
    Progress,
    Notice,
    Ambient,
    User,
}

enum TelemetryCmd {
    HintPath { path: PathBuf, emit_events: bool },
    SyncMetricsOnly,
    Shutdown,
}

#[derive(Debug, Clone)]
struct LastPetClick {
    at: Instant,
    zone: PetHitZone,
    xy: [f32; 2],
    pre_anger: u32,
    pre_sulk: bool,
    pre_activity: PetActivity,
    pre_expression: Expression,
    pre_activity_until: Option<Instant>,
    pre_headpat_combo: u32,
    pre_last_headpat: Option<Instant>,
    pre_last_poke: Option<Instant>,
    was_coax: bool,
}

#[derive(Debug)]
pub enum AppEvent {
    Hook(HookPayload),
    TelemetryUpdated(SessionPollUpdate),
    TelemetryMetricsOnly {
        active_path: Option<PathBuf>,
        metrics: TranscriptMetrics,
    },
    QuotaUpdated(QuotaStatus),
    TrayClick,
    TrayMenu(TrayAction),
}

struct QueuedBubble {
    text: String,
    override_secs: Option<u64>,
    expr: Option<Expression>,
    gesture: Option<SpeechGesture>,
    event_kind: String,
    category: BubbleCategory,
    expires_at: Instant,
    session_key: String,
    pending_commit: Option<PendingUtterance>,
}

struct BubbleState {
    full_text: String,
    event_kind: String,
    total_chars: usize,
    shown_chars: usize,
    char_timer: f32,
    char_interval: f32,
    hold_secs: f32,
    finished_at: Option<Instant>,
    paused_elapsed: f32,
    shown_at: Instant,
}

impl BubbleState {
    fn new(text: String, event_kind: String, override_secs: Option<u64>, now: Instant) -> Self {
        let total_chars = text.chars().count();
        let has_cjk = text
            .chars()
            .any(|c| ('\u{3040}'..='\u{9FFF}').contains(&c));
        let char_interval = if has_cjk { 0.036 } else { 0.018 };
        let hold_secs = override_secs
            .map(|s| s as f32)
            .unwrap_or_else(|| {
                (1.8 + total_chars as f32 * if has_cjk { 0.08 } else { 0.036 }).clamp(2.4, 6.2)
            });
        let finished_immediately = event_kind == "WaitingUserInput" || total_chars == 0;
        Self {
            full_text: text,
            event_kind,
            total_chars,
            shown_chars: if finished_immediately { total_chars } else { 0 },
            char_timer: 0.0,
            char_interval,
            hold_secs,
            finished_at: finished_immediately.then_some(now),
            paused_elapsed: 0.0,
            shown_at: now,
        }
    }

    fn finish_typing(&mut self, now: Instant) {
        self.shown_chars = self.total_chars;
        self.finished_at = Some(now);
    }

    fn remaining_secs(&self) -> f32 {
        if self.is_typing() {
            f32::INFINITY
        } else {
            (self.hold_secs - self.paused_elapsed).max(0.0)
        }
    }

    fn is_typing(&self) -> bool {
        self.shown_chars < self.total_chars
    }

    fn visible_slice(&self) -> &str {
        if self.shown_chars >= self.total_chars {
            return &self.full_text;
        }
        let end = self
            .full_text
            .char_indices()
            .nth(self.shown_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(self.full_text.len());
        &self.full_text[..end]
    }

    fn advance(&mut self, dt: f32, now: Instant, hovered: bool) -> bool {
        if self.shown_chars < self.total_chars {
            self.char_timer += dt;
            while self.char_timer >= self.char_interval && self.shown_chars < self.total_chars {
                self.char_timer -= self.char_interval;
                self.shown_chars += 1;
            }
            if self.shown_chars >= self.total_chars {
                self.finished_at = Some(now);
            }
            false
        } else if hovered {
            false
        } else {
            self.paused_elapsed += dt;
            self.paused_elapsed >= self.hold_secs
        }
    }

    fn alpha(&self, now: Instant) -> f32 {
        let age = now.duration_since(self.shown_at).as_secs_f32();
        let rem = if self.is_typing() {
            1.0
        } else {
            (self.hold_secs - self.paused_elapsed).max(0.0)
        };
        (age / 0.16).min(1.0).min((rem / 0.4).min(1.0))
    }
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

#[cfg(windows)]
struct SingleInstanceGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_invalid() {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::PCWSTR;
    let wide: Vec<u16> = OsStr::new("Local\\gemini-chan-daemon-v1")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let h = CreateMutexW(None, false, PCWSTR(wide.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(h);
            return None;
        }
        Some(SingleInstanceGuard(h))
    }
}

#[allow(clippy::type_complexity)]
fn load_pack_bundle(
    pack_path: &Path,
    config: &AppConfig,
    lang: Lang,
    allow_dialogue_fallback: bool,
) -> Result<(PackSource, Option<PackManifest>, PuppetAssets, DialogueEngine), String> {
    let pack_source = PackSource::open(pack_path)?;
    let manifest = load_pack_manifest(&pack_source).ok();
    let rig_rel = resolve_rig_rel(&pack_source, manifest.as_ref());
    let assets = PuppetAssets::load_from_source_with_rig(&pack_source, &rig_rel)?;
    let candidates = manifest
        .as_ref()
        .map(|m| m.dialogue_candidates(lang))
        .unwrap_or_default();
    let primary_rel = manifest.as_ref().and_then(|m| m.dialogue_for(lang));
    let fallback_path = config.resolve_default_dialogue_path_for(lang);
    let dialogue = match DialogueEngine::load_from_pack_for_lang_with_candidates(
        &pack_source,
        primary_rel,
        &candidates,
        config.dialogue_path.as_deref(),
        &fallback_path,
        lang,
    ) {
        Ok(d) => d,
        Err(e) if allow_dialogue_fallback && config.dialogue_path.is_some() => {
            tracing::warn!("External dialogue failed ({e}); retrying pack dialogue");
            DialogueEngine::load_from_pack_for_lang_with_candidates(
                &pack_source,
                primary_rel,
                &candidates,
                None,
                &fallback_path,
                lang,
            )?
        }
        Err(e) => return Err(e),
    };
    Ok((pack_source, manifest, assets, dialogue))
}

pub fn run_daemon() -> Result<(), String> {
    #[cfg(windows)]
    let _instance_guard = match acquire_single_instance() {
        Some(g) => g,
        None => {
            tracing::info!("Another gemini-chan daemon instance is already running; exiting.");
            return Ok(());
        }
    };

    let (mut config, config_warning) = AppConfig::load_checked();
    let lang = config.resolved_lang();
    let search_dirs = config.pack_search_dirs();
    let requested_path = config.resolve_pack_dir();
    let fonts_dir = config.resolve_fonts_dir();

    let mut candidate_paths = vec![requested_path];
    let discovered = discover_packs_in(&search_dirs);
    if let Some(chibi) = discovered.iter().find(|p| p.manifest.id == "gemini-chibi") {
        if !candidate_paths.contains(&chibi.dir) {
            candidate_paths.push(chibi.dir.clone());
        }
    }
    for entry in &discovered {
        if !candidate_paths.contains(&entry.dir) {
            candidate_paths.push(entry.dir.clone());
        }
    }

    let mut loaded: Option<(PackSource, Option<PackManifest>, PuppetAssets, DialogueEngine)> = None;
    let mut last_err = String::new();
    for cand in candidate_paths {
        match load_pack_bundle(&cand, &config, lang, true) {
            Ok(bundle) => {
                loaded = Some(bundle);
                break;
            }
            Err(err) => {
                tracing::warn!("Failed to load pack candidate {}: {err}", cand.display());
                last_err = err;
            }
        }
    }
    let (pack_source, manifest, assets, dialogue) = loaded
        .ok_or_else(|| format!("No loadable character pack found (last error: {last_err})"))?;

    if let Some(m) = &manifest {
        if m.id != config.active_pack {
            tracing::info!(
                "Falling back from configured pack '{}' to '{}'",
                config.active_pack,
                m.id
            );
            config.active_pack = m.id.clone();
            config.assets_dir = None;
        }
    }

    let pack_icon_rel = manifest
        .as_ref()
        .map(|m| m.icon.as_str())
        .unwrap_or("icon.png");
    let pack_display_name = manifest
        .as_ref()
        .map(|m| m.display_name(lang))
        .unwrap_or(&config.active_pack);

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

    let brain_scan = scan_brain_sessions();
    let (telemetry_tx, telemetry_thread, initial_metrics, initial_path) =
        start_telemetry_worker(brain_scan, proxy.clone());

    let mut app = DaemonApp::new(
        config,
        config_warning,
        &pack_source,
        &fonts_dir,
        assets,
        dialogue,
        initial_metrics,
        initial_path,
        telemetry_tx,
        telemetry_thread,
        proxy,
        tray,
        _pipe_guard,
    );

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event_loop error: {e}"))
}

fn start_telemetry_worker(
    initial_scan: BrainScan,
    proxy: EventLoopProxy<AppEvent>,
) -> (
    mpsc::Sender<TelemetryCmd>,
    Option<JoinHandle<()>>,
    TranscriptMetrics,
    Option<PathBuf>,
) {
    let mut reg = SessionRegistry::new();
    let seeded = reg.seed_startup(&initial_scan, SystemTime::now());
    let initial_metrics = seeded
        .as_ref()
        .map(|s| s.metrics.clone())
        .unwrap_or_default();
    let initial_path = seeded.as_ref().and_then(|s| s.active_path.clone());

    let (cmd_tx, cmd_rx) = mpsc::channel::<TelemetryCmd>();
    let (fs_tx, fs_rx) = mpsc::channel::<()>();
    let (brain_tx, brain_rx) = mpsc::channel::<()>();

    let handle = thread::Builder::new()
        .name("telemetry-worker".into())
        .spawn(move || {
            let mut _active_watcher = start_transcript_fs_watcher(reg.active_path(), fs_tx.clone());
            let _brain_watcher = start_brain_roots_watcher(brain_tx);
            let mut watched_dir = reg
                .active_path()
                .and_then(Path::parent)
                .map(Path::to_path_buf);
            let mut last_scan = Instant::now();
            let mut last_poll = Instant::now();
            let mut cached_active_sessions = initial_scan.active_sessions;
            let mut cached_today_sessions = initial_scan.today_sessions;

            loop {
                let _keep_watcher = &_active_watcher;
                let _keep_brain_watcher = &_brain_watcher;
                match cmd_rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(TelemetryCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = _keep_watcher;
                        let _ = _keep_brain_watcher;
                        break;
                    }
                    Ok(TelemetryCmd::HintPath { path: hint, emit_events }) => {
                        let scan = scan_brain_sessions();
                        cached_active_sessions = scan.active_sessions;
                        cached_today_sessions = scan.today_sessions;
                        last_scan = Instant::now();
                        last_poll = last_scan;
                        if let Some(upd) = reg.poll_update(&scan, Some(&hint), emit_events) {
                            let new_dir = upd
                                .active_path
                                .as_deref()
                                .and_then(Path::parent)
                                .map(Path::to_path_buf);
                            if new_dir != watched_dir {
                                _active_watcher =
                                    start_transcript_fs_watcher(upd.active_path.as_deref(), fs_tx.clone());
                                watched_dir = new_dir;
                            }
                            if emit_events {
                                let _ = proxy.send_event(AppEvent::TelemetryUpdated(upd));
                            } else {
                                let _ = proxy.send_event(AppEvent::TelemetryMetricsOnly {
                                    active_path: upd.active_path,
                                    metrics: upd.metrics,
                                });
                            }
                        }
                        continue;
                    }
                    Ok(TelemetryCmd::SyncMetricsOnly) => {
                        let scan = scan_brain_sessions();
                        cached_active_sessions = scan.active_sessions;
                        cached_today_sessions = scan.today_sessions;
                        let pinned = reg
                            .active_path()
                            .filter(|p| p.exists())
                            .map(Path::to_path_buf);
                        if let Some(mut upd) = reg.poll_update(&scan, pinned.as_deref(), true) {
                            let new_dir = upd
                                .active_path
                                .as_deref()
                                .and_then(Path::parent)
                                .map(Path::to_path_buf);
                            if new_dir != watched_dir {
                                _active_watcher =
                                    start_transcript_fs_watcher(upd.active_path.as_deref(), fs_tx.clone());
                                watched_dir = new_dir;
                            }
                            upd.events.retain(|e| {
                                !matches!(
                                    e,
                                    TranscriptEvent::TurnStarted
                                        | TranscriptEvent::ToolActivity { .. }
                                        | TranscriptEvent::FileTouched { .. }
                                        | TranscriptEvent::SessionSwitched { .. }
                                )
                            });
                            if !upd.events.is_empty() || upd.switched {
                                let _ = proxy.send_event(AppEvent::TelemetryUpdated(upd));
                            } else {
                                let _ = proxy.send_event(AppEvent::TelemetryMetricsOnly {
                                    active_path: upd.active_path,
                                    metrics: upd.metrics,
                                });
                            }
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }

                // Coalesce bursty filesystem notifications
                let mut fs_dirty = false;
                while fs_rx.try_recv().is_ok() {
                    fs_dirty = true;
                }
                let mut brain_dirty = false;
                while brain_rx.try_recv().is_ok() {
                    brain_dirty = true;
                }

                let now = Instant::now();
                let scan_interval = if reg.active_path().is_some() {
                    Duration::from_millis(4500)
                } else {
                    Duration::from_secs(10)
                };
                if fs_dirty
                    || brain_dirty
                    || now.duration_since(last_scan) >= scan_interval
                    || now.duration_since(last_poll) >= Duration::from_secs(2)
                {
                    let active_missing = reg.active_path().is_some_and(|p| !p.exists());
                    let need_full_scan =
                        brain_dirty || active_missing || now.duration_since(last_scan) >= scan_interval;
                    let mut scan = if need_full_scan || reg.active_path().is_none() {
                        last_scan = now;
                        let s = scan_brain_sessions();
                        cached_active_sessions = s.active_sessions;
                        cached_today_sessions = s.today_sessions;
                        s
                    } else {
                        let entries = reg
                            .active_path()
                            .map(|p| {
                                let modified = std::fs::metadata(p)
                                    .and_then(|m| m.modified())
                                    .unwrap_or(SystemTime::UNIX_EPOCH);
                                vec![(modified, p.to_path_buf())]
                            })
                            .unwrap_or_default();
                        BrainScan {
                            latest: reg.active_path().filter(|p| p.exists()).map(Path::to_path_buf),
                            all_entries: entries,
                            active_sessions: cached_active_sessions,
                            today_sessions: cached_today_sessions,
                        }
                    };
                    if !need_full_scan {
                        if let Some(prev) = reg.active_path() {
                            scan.latest = prev.exists().then(|| prev.to_path_buf());
                        }
                    }
                    last_poll = now;
                    if let Some(upd) = reg.poll_update(&scan, None, true) {
                        let new_dir = upd
                            .active_path
                            .as_deref()
                            .and_then(Path::parent)
                            .map(Path::to_path_buf);
                        if new_dir != watched_dir {
                            _active_watcher =
                                start_transcript_fs_watcher(upd.active_path.as_deref(), fs_tx.clone());
                            watched_dir = new_dir;
                        }
                        let _ = proxy.send_event(AppEvent::TelemetryUpdated(upd));
                    }
                }
            }
        })
        .ok();

    (cmd_tx, handle, initial_metrics, initial_path)
}

fn start_transcript_fs_watcher(
    path: Option<&Path>,
    tx: mpsc::Sender<()>,
) -> Option<RecommendedWatcher> {
    let target = path?.to_path_buf();
    let dir = target.parent()?.to_path_buf();
    let file_name = target.file_name()?.to_os_string();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_))
                && ev
                    .paths
                    .iter()
                    .any(|p| p.file_name() == Some(file_name.as_os_str()))
            {
                let _ = tx.send(());
            }
        }
    })
    .ok()?;
    watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

fn start_brain_roots_watcher(tx: mpsc::Sender<()>) -> Option<RecommendedWatcher> {
    let home = dirs::home_dir()?;
    let roots = [
        home.join(".gemini").join("antigravity").join("brain"),
        home.join(".gemini").join("antigravity-ide").join("brain"),
        home.join(".gemini").join("antigravity-cli").join("brain"),
    ];
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_))
            {
                let _ = tx.send(());
            }
        }
    })
    .ok()?;
    let mut watched_any = false;
    for root in roots {
        if root.is_dir() && watcher.watch(&root, RecursiveMode::NonRecursive).is_ok() {
            watched_any = true;
        }
    }
    watched_any.then_some(watcher)
}

struct DaemonApp {
    config: AppConfig,
    startup_warning: Option<String>,
    pending_config_error: Option<String>,
    save_error_shown: bool,
    assets: PuppetAssets,
    puppet: PuppetController,
    dialogue: DialogueEngine,
    agg: FactAggregator,
    latest_metrics: TranscriptMetrics,
    watched_transcript_path: Option<PathBuf>,
    telemetry_tx: mpsc::Sender<TelemetryCmd>,
    telemetry_thread: Option<JoinHandle<()>>,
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
    click_through_until: Option<Instant>,
    menu_open: bool,
    pressed_menu_action: Option<QuickAction>,
    hud_expanded: bool,
    hovered_action: Option<QuickAction>,
    bubble: Option<BubbleState>,
    bubble_queue: VecDeque<QueuedBubble>,
    last_layout: UiLayoutRects,
    hud_visual_pos: Option<[f32; 2]>,
    hud_animating: bool,
    last_bubble_rect: Option<RectF>,
    last_hittest: bool,
    last_frame: Instant,
    next_frame_at: Instant,
    next_input_poll_at: Instant,
    redraw_scheduled: bool,
    fully_occluded: bool,
    motion_clock: f32,
    idle_quip_timer: Instant,
    last_quota_recompute: Instant,
    last_chatter_broadcast: Instant,
    last_alert_broadcast: Instant,
    last_stop_hook_at: Instant,
    last_transcript_turn_done_at: Instant,
    last_error_event_at: Instant,
    last_active_follow_scan: Instant,
    last_z_sync: Option<(isize, ScreenRect, ScreenRect, Instant)>,

    drag_active: bool,
    drag_moved: bool,
    drag_announced: bool,
    drag_perch_preview: Option<(PerchTarget, bool)>,
    drag_side_preview: Option<(SidePerchTarget, bool)>,
    pressed_zone: PetHitZone,
    drag_start_cursor: [i32; 2],
    drag_start_win: [i32; 2],
    drag_last_cursor_x: i32,
    drag_last_sample_at: Option<Instant>,
    drag_last_dir: i8,
    drag_reversals: u32,
    drag_shake_window_start: Instant,
    drag_vx: f32,

    last_quota_tier: String,
    last_reset_soon_announced_at: Option<DateTime<Utc>>,
    last_ctx_high_alert: Instant,
    last_long_run_alert: Instant,
    last_long_session_alert: Instant,
    last_friday_alert: Instant,
    last_multi_session_alert: Instant,
    last_ambient_quip: Instant,
    last_pet_click: Option<LastPetClick>,

    perched_hwnd: Option<isize>,
    perch_rel_x: i32,
    perch_anchor_x: i32,
    last_perch_rect: Option<ScreenRect>,
    side_peek_edge: Option<SideEdge>,
    side_peek_rel_y: i32,
    side_peek_cursor_near: bool,
    last_side_peek_found_at: Instant,
    last_side_peek_idle_at: Instant,
    shake_energy: f32,
    shake_cooldown_until: Instant,

    stroll_target_x: Option<f32>,
    stroll_rel_x_f: f32,
    stroll_dir: i32,
    stroll_sprint: bool,
    stroll_next_at: Instant,
    bonk_recoil_remaining: f32,
    bonk_recoil_dir: f32,

    leaving_started_at: Option<Instant>,

    idle_play: Option<IdlePlayState>,
    next_idle_play_at: Instant,
    idle_play_seq: usize,
    hud_tinker: Option<HudTinkerState>,
    hud_alpha: f32,
    hud_hover_enter_at: Option<Instant>,
    hud_hover_last_inside_at: Option<Instant>,
    hud_hover_shown: bool,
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
        startup_warning: Option<String>,
        pack: &PackSource,
        fonts_dir: &Path,
        assets: PuppetAssets,
        dialogue: DialogueEngine,
        latest_metrics: TranscriptMetrics,
        watched_transcript_path: Option<PathBuf>,
        telemetry_tx: mpsc::Sender<TelemetryCmd>,
        telemetry_thread: Option<JoinHandle<()>>,
        proxy: EventLoopProxy<AppEvent>,
        tray: TrayHandle,
        pipe_guard: PipeServerGuard,
    ) -> Self {
        let puppet = PuppetController::new(&assets);
        let mut agg = FactAggregator::new();
        let initial_hud_mode = config.resolved_hud_mode();
        agg.hud_hidden = initial_hud_mode == HudDisplayMode::Hidden;
        agg.privacy_mode = config.privacy_mode;
        if let Some(p) = &watched_transcript_path {
            agg.switch_session(&canonical_session_key_from_path(p));
        }
        agg.update_metrics(&latest_metrics);
        if latest_metrics.run_phase == RunPhase::Running {
            agg.mark_live_agy_state(true, false, false);
        } else if latest_metrics.run_phase == RunPhase::WaitingInput {
            agg.activity = PetActivity::Idle;
            agg.expression = Expression::Surprised;
            agg.activity_until = None;
        }
        let initial_session_title = latest_metrics.session_title.clone();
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
            None,
        );

        Self {
            config,
            startup_warning,
            pending_config_error: None,
            save_error_shown: false,
            assets,
            puppet,
            dialogue,
            agg,
            latest_metrics,
            watched_transcript_path,
            telemetry_tx,
            telemetry_thread,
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
            click_through_until: None,
            menu_open: false,
            pressed_menu_action: None,
            hud_expanded: false,
            hovered_action: None,
            bubble: None,
            bubble_queue: VecDeque::new(),
            last_layout,
            hud_visual_pos: None,
            hud_animating: false,
            last_bubble_rect: None,
            last_hittest: true,
            last_frame: now,
            next_frame_at: now,
            next_input_poll_at: now,
            redraw_scheduled: false,
            fully_occluded: false,
            motion_clock: 0.0,
            idle_quip_timer: now,
            last_quota_recompute: now,
            last_chatter_broadcast: now - Duration::from_secs(30),
            last_alert_broadcast: now - Duration::from_secs(30),
            last_stop_hook_at: now - Duration::from_secs(30),
            last_transcript_turn_done_at: now - Duration::from_secs(30),
            last_error_event_at: now - Duration::from_secs(30),
            last_active_follow_scan: now,
            last_z_sync: None,
            drag_active: false,
            drag_moved: false,
            drag_announced: false,
            drag_perch_preview: None,
            drag_side_preview: None,
            pressed_zone: PetHitZone::None,
            drag_start_cursor: [0, 0],
            drag_start_win: [0, 0],
            drag_last_cursor_x: 0,
            drag_last_sample_at: None,
            drag_last_dir: 0,
            drag_reversals: 0,
            drag_shake_window_start: now,
            drag_vx: 0.0,
            last_quota_tier: "unknown".into(),
            last_reset_soon_announced_at: None,
            last_ctx_high_alert: now - Duration::from_secs(3600),
            last_long_run_alert: now - Duration::from_secs(3600),
            last_long_session_alert: now - Duration::from_secs(7200),
            last_friday_alert: now - Duration::from_secs(86400),
            last_multi_session_alert: now - Duration::from_secs(3600),
            last_ambient_quip: now,
            last_pet_click: None,
            perched_hwnd: None,
            perch_rel_x: 120,
            perch_anchor_x: 120,
            last_perch_rect: None,
            side_peek_edge: None,
            side_peek_rel_y: 160,
            side_peek_cursor_near: false,
            last_side_peek_found_at: now - Duration::from_secs(30),
            last_side_peek_idle_at: now,
            shake_energy: 0.0,
            shake_cooldown_until: now,
            stroll_target_x: None,
            stroll_rel_x_f: 120.0,
            stroll_dir: 1,
            stroll_sprint: false,
            stroll_next_at: now + Duration::from_secs(36),
            bonk_recoil_remaining: 0.0,
            bonk_recoil_dir: 0.0,
            leaving_started_at: None,
            idle_play: None,
            next_idle_play_at: now + Duration::from_secs(34),
            idle_play_seq: 0,
            hud_tinker: None,
            hud_alpha: if initial_hud_mode == HudDisplayMode::Always {
                1.0
            } else {
                0.0
            },
            hud_hover_enter_at: None,
            hud_hover_last_inside_at: None,
            hud_hover_shown: false,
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

    fn side_peek_outside(&self) -> Option<UiSide> {
        match self.agg.posture {
            PetPosture::SidePeekLeft => Some(UiSide::Left),
            PetPosture::SidePeekRight => Some(UiSide::Right),
            _ => None,
        }
    }

    fn side_peek_screen_bounds(
        anchor_sx: i32,
        mid_sy: i32,
        side: SideEdge,
        sf: f32,
    ) -> ScreenRect {
        let out_w = (132.0 * sf).round() as i32;
        let in_pad = (6.0 * sf).round() as i32;
        let (left, right) = match side {
            SideEdge::Left => (anchor_sx - out_w, anchor_sx + in_pad),
            SideEdge::Right => (anchor_sx - in_pad, anchor_sx + out_w),
        };
        ScreenRect {
            left,
            top: mid_sy - (122.0 * sf).round() as i32,
            right,
            bottom: mid_sy + (112.0 * sf).round() as i32,
        }
    }

    fn side_peek_overlay_bounds(
        anchor_sx: i32,
        mid_sy: i32,
        side: SideEdge,
        win_x: i32,
        win_y: i32,
        sf: f32,
        hud_rect: Option<RectF>,
    ) -> ScreenRect {
        let mut b = Self::side_peek_screen_bounds(anchor_sx, mid_sy, side, sf);
        if let Some(hr) = hud_rect {
            b.left = b.left.min(win_x + (hr.x * sf).floor() as i32);
            b.top = b.top.min(win_y + (hr.y * sf).floor() as i32);
            b.right = b.right.max(win_x + ((hr.x + hr.w) * sf).ceil() as i32);
            b.bottom = b.bottom.max(win_y + ((hr.y + hr.h) * sf).ceil() as i32);
        }
        b
    }

    fn clamp_side_peek_anchor_y_with(
        platform: &dyn DesktopPlatform,
        rect: ScreenRect,
        desired_sy: i32,
        sf: f32,
    ) -> (i32, i32) {
        let wa =
            platform.monitor_work_area_for_point((rect.left + rect.right) / 2, desired_sy);
        let win_min = rect.top + 70;
        let win_max = (rect.bottom - 70).max(win_min);
        let mon_min = wa.top + (130.0 * sf).round() as i32;
        let mon_max = (wa.bottom - (115.0 * sf).round() as i32).max(mon_min);
        let min_y = win_min.max(mon_min);
        let max_y = win_max.min(mon_max);
        let anchor_sy = if min_y <= max_y {
            desired_sy.clamp(min_y, max_y)
        } else {
            desired_sy.clamp(win_min, win_max)
        };
        let rel_y = (anchor_sy - rect.top).clamp(70, (rect.height() - 70).max(70));
        (anchor_sy, rel_y)
    }

    fn clamp_side_peek_anchor_y(
        &self,
        rect: ScreenRect,
        desired_sy: i32,
        sf: f32,
    ) -> (i32, i32) {
        Self::clamp_side_peek_anchor_y_with(self.platform.as_ref(), rect, desired_sy, sf)
    }

    fn hud_target_alpha(&self) -> f32 {
        if self.menu_open && self.agg.is_side_peeking() {
            return 0.0;
        }
        match self.config.resolved_hud_mode() {
            HudDisplayMode::Always => 1.0,
            HudDisplayMode::Hidden => 0.0,
            HudDisplayMode::Hover => {
                if self.hud_hover_shown || self.hud_tinker.is_some() {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    fn save_config(&mut self) {
        if let Err(err) = self.config.save() {
            tracing::warn!("Failed to save config: {err}");
            if !self.save_error_shown {
                self.save_error_shown = true;
                let lang = self.config.resolved_lang();
                self.pending_config_error = Some(i18n::fallback_config_error(&err, lang));
            }
        } else {
            self.save_error_shown = false;
        }
    }

    fn maybe_announce_quota_reset_soon(&mut self, suppress_override: bool) {
        if self.agg.quota_reset_soon
            && self.agg.quota_reset_at.is_some()
            && self.last_reset_soon_announced_at != self.agg.quota_reset_at
            && self.speak("QuotaResetSoon", false)
        {
            self.last_reset_soon_announced_at = self.agg.quota_reset_at;
            if !suppress_override {
                self.puppet.trigger_mesh_override("resetSoon", 3.2, Some("hop"));
            }
        }
    }

    fn sync_quota_for_model_family(&mut self, prev_family: &str) {
        if self.latest_metrics.model_family != prev_family && self.last_quota.available {
            self.agg.update_quota(&self.last_quota);
            self.last_quota_tier = self.agg.quota_mood.clone();
        }
    }

    fn click_through_active(&self) -> bool {
        self.click_through_until
            .is_some_and(|until| Instant::now() < until)
    }

    fn set_hud_mode(&mut self, mode: HudDisplayMode) {
        let lang = self.config.resolved_lang();
        self.config.set_hud_mode(mode);
        self.agg.hud_hidden = mode == HudDisplayMode::Hidden;
        self.hud_hover_enter_at = None;
        self.hud_hover_last_inside_at = None;
        self.hud_hover_shown = false;
        self.save_config();
        self._tray
            .sync_config_checks(&self.config, self.click_through_active(), lang);
        self.speak_or_fallback(
            "HudModeChanged",
            i18n::fallback_hud_mode(mode, lang),
            4,
        );
    }

    fn min_side_margin_px(&self, sf: f32) -> i32 {
        (110.0 * self.config.pet_scale * sf).round() as i32
    }

    fn sync_perch_z_throttled(
        &mut self,
        target_hwnd: isize,
        bounds: ScreenRect,
        now: Instant,
    ) -> bool {
        let rect = self.platform.tracked_window_rect(target_hwnd).unwrap_or(bounds);
        if let Some((prev_h, prev_r, prev_b, prev_t)) = self.last_z_sync {
            if prev_h == target_hwnd
                && prev_r == rect
                && prev_b == bounds
                && now.duration_since(prev_t) < Duration::from_millis(350)
            {
                return self.fully_occluded;
            }
        }
        let occ = self
            .platform
            .sync_perch_z_order(self.self_hwnd, target_hwnd, bounds);
        self.last_z_sync = Some((target_hwnd, rect, bounds, now));
        occ
    }

    fn active_hud_rect(&self) -> Option<RectF> {
        (self.hud_alpha > 0.25 && self.ui_raster.cached_hud().is_some())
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
        if (self.drag_active && self.drag_moved)
            || self.window_fall.is_some()
            || self.leaving_started_at.is_some()
            || self.bonk_recoil_remaining > 0.0
            || (self.hud_alpha - self.hud_target_alpha()).abs() > 0.01
        {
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
            || self.drag_side_preview.is_some()
        {
            return Duration::from_millis(22);
        }
        if self.bubble.as_ref().is_some_and(|b| b.is_typing()) {
            return Duration::from_millis(33);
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
                    || b.remaining_secs() < 0.45
            })
            .unwrap_or(false);
        if self.agg.is_sleeping()
            && !self.drag_active
            && !self.menu_open
            && !has_active_particles
            && !bubble_fading
            && !self.puppet.has_active_impulse()
        {
            return Duration::from_millis(166);
        }
        if self.drag_active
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
            return Duration::from_millis(40);
        }
        Duration::from_millis(66)
    }

    fn clear_stroll(&mut self) {
        let had_stroll = self.stroll_target_x.take().is_some();
        self.stroll_sprint = false;
        if (had_stroll || self.idle_play.is_none()) && self.agg.activity == PetActivity::Strolling {
            self.agg.activity = PetActivity::Idle;
            self.agg.expression = Expression::Smile;
        }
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
        self.clear_stroll();
        self.next_idle_play_at = now + Duration::from_secs(40);
    }

    fn cancel_active_drag(&mut self) {
        if !self.drag_active {
            return;
        }
        self.drag_active = false;
        self.drag_moved = false;
        self.drag_announced = false;
        self.drag_perch_preview = None;
        self.drag_side_preview = None;
        self.drag_vx = 0.0;
        self.pressed_zone = PetHitZone::None;
        self.drag_last_sample_at = None;
        if self.agg.posture == PetPosture::Dragged {
            self.agg.posture = PetPosture::Grounded;
            if self.agg.run_phase == RunPhase::Running {
                self.agg.activity = PetActivity::Working;
                if !self.agg.expression.is_working_steady() {
                    self.agg.expression = if self.agg.error_streak > 0 || self.agg.ctx_pct >= 0.72 {
                        Expression::Jitome
                    } else {
                        Expression::Serious
                    };
                }
            } else {
                self.agg.activity = PetActivity::Idle;
                self.agg.expression = Expression::Smile;
            }
        }
    }

    fn start_hud_tinker(&mut self, intense: bool, speak_event: Option<&str>) -> bool {
        if self.drag_active
            || self.window_fall.is_some()
            || self.agg.is_sleeping()
            || self.agg.activity == PetActivity::Working
        {
            return false;
        }
        if matches!(
            self.idle_play.as_ref().map(|p| &p.phase),
            Some(IdlePlayPhase::Gliding { .. })
        ) {
            return false;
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
        if let Some(ev) = speak_event {
            self.speak(ev, false);
        }
        true
    }

    fn is_winter_outfit(&self) -> bool {
        if !self.assets.rig.has_winter_outfit() {
            return false;
        }
        match self.config.outfit_for_pack(&self.config.active_pack) {
            OutfitSetting::Winter => true,
            OutfitSetting::Default | OutfitSetting::Named(_) => false,
            OutfitSetting::Auto => is_winter_season(Local::now().date_naive()),
        }
    }

    fn resolve_active_outfit(&self) -> String {
        if self.assets.rig.has_winter_outfit() {
            return if self.is_winter_outfit() {
                "winter".into()
            } else {
                "default".into()
            };
        }
        if !self.assets.rig.has_named_outfits() {
            return "default".into();
        }
        match self.config.outfit_for_pack(&self.config.active_pack) {
            OutfitSetting::Default => "default".into(),
            OutfitSetting::Named(id) => self
                .assets
                .rig
                .find_outfit(&id)
                .map(|o| o.id.clone())
                .unwrap_or_else(|| "default".into()),
            OutfitSetting::Winter => self
                .assets
                .rig
                .find_outfit("winter")
                .map(|o| o.id.clone())
                .unwrap_or_else(|| "default".into()),
            OutfitSetting::Auto => self
                .assets
                .rig
                .match_outfit_for_model(&self.agg.model_short, &self.agg.model_family)
                .map(|o| o.id.clone())
                .unwrap_or_else(|| "default".into()),
        }
    }

    fn sync_active_outfit(&mut self) -> bool {
        let resolved = self.resolve_active_outfit();
        let changed = self.agg.active_outfit != resolved;
        if !self.puppet.is_mesh() && resolved != "default" {
            match self.assets.ensure_outfit_loaded(&resolved) {
                Ok(true) => {
                    if let Some(r) = &mut self.renderer {
                        r.upload_extra_character_textures(&mut self.assets.textures);
                    }
                    self.assets.release_cpu_rgba();
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!("Failed to load outfit '{resolved}': {e}");
                }
            }
        }
        if changed || self.assets.rig.has_named_outfits() {
            let merged_theme = self.assets.rig.resolved_ui_theme_for_outfit(&resolved);
            self.ui_raster.set_theme(
                crate::render::overlay_ui::ResolvedUiTheme::from_config(merged_theme.as_ref()),
            );
        }
        self.agg.active_outfit = resolved;
        changed
    }

    fn trigger_greeting_pose(&mut self) {
        let now_local = Local::now();
        if let Some(fest) = festival_for(now_local.date_naive()) {
            self.puppet.trigger_mesh_override(fest, 5.2, Some("hop"));
        } else {
            let slot = time_slot_for(now_local.hour());
            let pose = match slot {
                "morning" => "greet_morning",
                "noon" => "greet_noon",
                "afternoon" => "greet_afternoon",
                "evening" => "greet_evening",
                "dawn" => "greet_dawn",
                _ => "greet_night",
            };
            self.puppet.trigger_mesh_override(pose, 4.6, Some("hop"));
        }
    }

    fn trigger_poke_feedback(&mut self) {
        let ev = self.agg.record_poke();
        self.puppet.trigger_cutout_poke(ev);
        match ev {
            "PokeSurprised" => self.puppet.trigger_mesh_override("surprised", 2.0, Some("gasp")),
            "PokeAnnoyed" => self.puppet.trigger_mesh_override("annoyed", 2.8, Some("recoil")),
            "PokePuffed" => self.puppet.trigger_mesh_override("puffed", 3.6, Some("squish")),
            "PokeRedhot" => self.puppet.trigger_mesh_override("redhot", 4.5, Some("shiver")),
            _ => self.puppet.trigger_mesh_override("sulk", 4.0, None),
        }
        self.speak(ev, true);
    }

    fn speak(&mut self, event_kind: &str, force_user: bool) -> bool {
        self.speak_with_duration(event_kind, force_user, None, BubblePolicy::Normal)
    }

    fn speak_policy(&mut self, event_kind: &str, force_user: bool, policy: BubblePolicy) -> bool {
        self.speak_with_duration(event_kind, force_user, None, policy)
    }

    fn speak_or_fallback(&mut self, event_kind: &str, fallback_text: &str, secs: u64) -> bool {
        if !self.speak_with_duration(event_kind, true, Some(secs), BubblePolicy::Normal) {
            return self.show_custom_bubble_policy(fallback_text, secs, BubblePolicy::Normal);
        }
        true
    }

    fn bubble_category_for(event_kind: &str, force_user: bool) -> BubbleCategory {
        if force_user {
            return BubbleCategory::User;
        }
        match event_kind {
            "ToolActivity" | "FocusUpdated" | "StepProgress" => BubbleCategory::Progress,
            "StepError" | "WaitingUserInput" | "TurnCompleted" | "TurnDoneBig" | "AgyTurnDone"
            | "Stop" | "StopError" | "StopCanceled" | "QuotaEmpty" | "QuotaCritical"
            | "QuotaLow" | "QuotaResetSoon" => BubbleCategory::Notice,
            _ => BubbleCategory::Ambient,
        }
    }

    fn bubble_category_rank(cat: BubbleCategory) -> u8 {
        match cat {
            BubbleCategory::Progress => 0,
            BubbleCategory::Ambient => 1,
            BubbleCategory::Notice => 2,
            BubbleCategory::User => 3,
        }
    }

    fn bubble_ttl_for(cat: BubbleCategory) -> Duration {
        match cat {
            BubbleCategory::Progress => Duration::from_secs(6),
            BubbleCategory::Notice => Duration::from_secs(18),
            BubbleCategory::Ambient => Duration::from_secs(10),
            BubbleCategory::User => Duration::from_secs(12),
        }
    }

    fn begin_farewell(&mut self) {
        if self.leaving_started_at.is_some() {
            return;
        }
        let now = Instant::now();
        self.leaving_started_at = Some(now);
        self.menu_open = false;
        self.drag_active = false;
        self.drag_moved = false;
        self.drag_perch_preview = None;
        self.drag_side_preview = None;
        self.cancel_idle_play(now);
        self.bubble_queue.clear();
        self.agg.activity = PetActivity::Happy;
        self.agg.expression = Expression::WinkLaugh;
        self.puppet.trigger_mesh_override("bye", 1.5, Some("leave"));
        self.puppet.trigger_cutout_farewell();
        let lang = self.config.resolved_lang();
        self.speak_or_fallback("AppQuit", i18n::fallback_farewell(lang), 2);
        self.bump_redraw_now();
    }

    fn trigger_run_wall_bonk(&mut self, dir: f32) {
        let now = Instant::now();
        self.stroll_sprint = false;
        self.stroll_target_x = None;
        self.bonk_recoil_remaining = 0.24;
        self.bonk_recoil_dir = -dir;
        self.agg.activity = PetActivity::ErrorShock;
        self.agg.expression = Expression::Dizzy;
        self.agg.activity_until = Some(now + Duration::from_secs(3));
        self.agg.last_activity = now;
        self.puppet.trigger_cutout_shaken();
        self.puppet.trigger_bounce(2.6);
        self.puppet.trigger_mesh_override("oops", 2.4, Some("squish"));
        self.speak("RunWallBonk", false);
    }

    fn speak_with_duration(
        &mut self,
        event_kind: &str,
        force_user: bool,
        override_secs: Option<u64>,
        policy: BubblePolicy,
    ) -> bool {
        if self.config.mute_bubbles && policy == BubblePolicy::Normal {
            return false;
        }
        let now = Instant::now();
        let bag = self.agg.snapshot(event_kind);
        let pending_opt = self.dialogue.prepare_at(&bag, force_user, now);
        let (raw_text, expr, topic, mood, pending_commit) = if let Some(p) = pending_opt {
            (
                p.utterance.text.clone(),
                p.utterance.expression,
                p.utterance.topic.clone(),
                p.utterance.mood.clone(),
                Some(p),
            )
        } else if !self.dialogue.has_rule_for(&bag) {
            if let Some(fb) = i18n::fallback_critical_alert(event_kind, self.config.resolved_lang()) {
                (fb.to_string(), None, "alert".to_string(), None, None)
            } else {
                return false;
            }
        } else {
            return false;
        };
        tracing::debug!("prepared [{}] (len={})", topic, raw_text.chars().count());
        let fitted = self.ui_raster.fit_bubble_text(&raw_text);
        let gesture = classify_speech_gesture(event_kind, &topic, mood.as_deref(), expr);
        if force_user || self.bubble.is_none() {
            if let Some(p) = &pending_commit {
                self.dialogue.commit_utterance(p, now);
            }
            if let Some(e) = expr {
                if self.agg.posture != PetPosture::Dragged
                    && self.agg.activity != PetActivity::Sleeping
                {
                    self.agg.expression = e;
                }
            }
            if !self.agg.is_sleeping() && self.agg.posture != PetPosture::Dragged {
                if let Some(g) = gesture {
                    self.puppet.trigger_speech_gesture(g);
                }
            }
            self.bubble = Some(BubbleState::new(
                fitted,
                event_kind.to_string(),
                override_secs,
                now,
            ));
        } else {
            let category = Self::bubble_category_for(event_kind, force_user);
            let queued = QueuedBubble {
                text: fitted,
                override_secs,
                expr,
                gesture,
                event_kind: event_kind.to_string(),
                category,
                expires_at: now + Self::bubble_ttl_for(category),
                session_key: self.agg.active_session_key().to_string(),
                pending_commit,
            };
            if category == BubbleCategory::Progress {
                self.bubble_queue
                    .retain(|q| q.category != BubbleCategory::Progress);
            }
            if self.bubble_queue.len() >= 2 {
                let new_rank = Self::bubble_category_rank(category);
                let lowest = self
                    .bubble_queue
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, q)| Self::bubble_category_rank(q.category))
                    .map(|(i, q)| (i, Self::bubble_category_rank(q.category)));
                if let Some((idx, min_rank)) = lowest {
                    if min_rank <= new_rank {
                        self.bubble_queue.remove(idx);
                    } else {
                        return false;
                    }
                }
            }
            self.bubble_queue.push_back(queued);
        }
        true
    }

    fn show_custom_bubble_policy(
        &mut self,
        text: impl Into<String>,
        secs: u64,
        policy: BubblePolicy,
    ) -> bool {
        if self.config.mute_bubbles && policy == BubblePolicy::Normal {
            return false;
        }
        let now = Instant::now();
        let raw = text.into();
        let fitted = self.ui_raster.fit_bubble_text(&raw);
        self.bubble = Some(BubbleState::new(fitted, "Custom".into(), Some(secs), now));
        true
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
        self.side_peek_edge = None;
        self.side_peek_cursor_near = false;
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
        self.hud_tinker = None;
        self.clear_stroll();
        self.perched_hwnd = None;
        self.last_perch_rect = None;
        self.last_z_sync = None;
        self.side_peek_edge = None;
        self.side_peek_cursor_near = false;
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

    fn apply_telemetry_update(&mut self, upd: SessionPollUpdate) {
        let prev_family = self.latest_metrics.model_family.clone();
        if upd.switched {
            self.bubble_queue.clear();
            let key = upd
                .active_path
                .as_ref()
                .map(|p| canonical_session_key_from_path(p))
                .unwrap_or_default();
            if key.is_empty() {
                self.agg.clear_disconnected_session();
                self.last_announced_session_title.clear();
            } else {
                self.agg.switch_session(&key);
            }
            self.watched_transcript_path = upd.active_path;
        }
        self.latest_metrics = upd.metrics;
        self.agg.update_metrics(&self.latest_metrics);
        self.sync_quota_for_model_family(&prev_family);
        if !upd.events.is_empty() {
            self.handle_transcript_events(upd.events);
        }
    }

    fn handle_transcript_events(&mut self, events: Vec<TranscriptEvent>) {
        if events.is_empty() {
            return;
        }
        let now = Instant::now();
        for ev in events {
            match ev {
                TranscriptEvent::ModelFamilyChanged { prev, next } => {
                    self.agg.model_family = next.clone();
                    if next == "claude" && prev != "claude" {
                        self.puppet.trigger_mesh_override("puffed", 3.4, Some("shake"));
                        self.speak("ModelRivalClaude", false);
                    } else if next == "gpt" && prev != "gpt" {
                        self.puppet.trigger_mesh_override("puffed", 3.4, Some("shake"));
                        self.speak("ModelRivalGpt", false);
                    } else if next == "gemini" && matches!(prev.as_str(), "claude" | "gpt") {
                        self.puppet.trigger_mesh_override("happy", 2.8, Some("bounce"));
                        self.speak("ModelBackGemini", false);
                    }
                }
                TranscriptEvent::TurnStarted => {
                    // Dismiss stale WaitingUserInput prompt & old progress once user replies.
                    if self
                        .bubble
                        .as_ref()
                        .is_some_and(|b| b.event_kind == "WaitingUserInput")
                    {
                        self.bubble = None;
                    }
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress && q.event_kind != "WaitingUserInput");
                    self.agg.mark_live_agy_state(true, false, false);
                }
                TranscriptEvent::ContextCompacted => {
                    self.agg.tool_category = "compacting".into();
                    self.agg.mark_live_agy_state(true, false, false);
                    self.puppet.trigger_mesh_override("compacting", 5.2, Some("squish"));
                    if self.speak("ContextCompact", true) {
                        self.last_alert_broadcast = now;
                    }
                }
                TranscriptEvent::SubagentLaunched { count, .. } => {
                    self.agg.subagent_count = count;
                    self.agg.tool_category = "delegating".into();
                    self.agg.mark_live_agy_state(true, false, false);
                    if count >= 2 {
                        self.puppet.trigger_mesh_override("proud", 2.8, Some("bounce"));
                        if now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(8)
                            && self.speak("SubagentMany", false)
                        {
                            self.last_chatter_broadcast = now;
                        }
                    } else {
                        self.puppet.trigger_mesh_override("delegating", 2.6, Some("hop"));
                        if now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(8)
                            && self.speak("SubagentStart", false)
                        {
                            self.last_chatter_broadcast = now;
                        }
                    }
                }
                TranscriptEvent::DrawingStarted => {
                    self.agg.tool_category = "drawing".into();
                    self.agg.mark_live_agy_state(true, false, false);
                    self.puppet.trigger_mesh_override("drawing", 4.0, Some("tailSwish"));
                    if now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(8)
                        && self.speak("ToolDrawing", false)
                    {
                        self.last_chatter_broadcast = now;
                    }
                }
                TranscriptEvent::SessionSwitched { title } => {
                    self.agg.session_title = title.clone();
                    if self.latest_metrics.run_phase == RunPhase::Running {
                        self.agg.mark_live_agy_state(true, false, false);
                    } else if self.latest_metrics.run_phase == RunPhase::WaitingInput
                        && self.agg.posture != PetPosture::Dragged
                    {
                        self.agg.run_phase = RunPhase::WaitingInput;
                        self.agg.activity = PetActivity::Idle;
                        self.agg.expression = Expression::Surprised;
                        self.agg.activity_until = None;
                    } else if self.agg.activity == PetActivity::Working
                        && self.agg.posture != PetPosture::Dragged
                    {
                        self.agg.activity = PetActivity::Idle;
                        self.agg.expression = Expression::Smile;
                        self.agg.activity_until = None;
                    }
                    if !title.is_empty()
                        && title != self.last_announced_session_title
                        && now.duration_since(self.last_session_switch_at) >= Duration::from_secs(25)
                        && now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(6)
                        && self.speak("SessionSwitched", false)
                    {
                        self.last_announced_session_title = title;
                        self.last_session_switch_at = now;
                        self.last_chatter_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.2);
                    }
                }
                TranscriptEvent::WaitingUserInput => {
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress);
                    self.agg.run_phase = RunPhase::WaitingInput;
                    self.agg.last_activity = now;
                    if self.agg.posture != PetPosture::Dragged {
                        self.agg.activity = PetActivity::Idle;
                        self.agg.expression = Expression::Surprised;
                        self.agg.activity_until = None;
                    }
                    self.puppet.trigger_soft_bounce(-1.8);
                    if self.speak("WaitingUserInput", true) {
                        self.last_alert_broadcast = now;
                    }
                }
                TranscriptEvent::StepError { detail } => {
                    if now.duration_since(self.last_error_event_at) < Duration::from_secs(2) {
                        continue;
                    }
                    self.last_error_event_at = now;
                    self.agg.record_transcript_error(&detail);
                    self.agg.mark_live_agy_state(false, true, false);
                    if now.duration_since(self.last_alert_broadcast) >= Duration::from_secs(5)
                        && self.speak("StepError", false)
                    {
                        self.last_alert_broadcast = now;
                        self.puppet.trigger_soft_bounce(-1.6);
                    }
                }
                TranscriptEvent::StepSucceeded => {
                    self.agg.clear_transcript_error();
                    self.bubble_queue.retain(|q| q.event_kind != "StepError");
                    if self.agg.run_phase == RunPhase::Error {
                        self.agg.run_phase = RunPhase::Running;
                    }
                }
                TranscriptEvent::PlanTransition { entering_exec } => {
                    self.agg.mark_live_agy_state(true, false, false);
                    if now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(8) {
                        let key = if entering_exec {
                            "PlanToExec"
                        } else {
                            "PlanToReview"
                        };
                        if self.speak(key, false) {
                            self.last_chatter_broadcast = now;
                        }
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
                    if now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(10)
                        && self.speak("StepProgress", false)
                    {
                        self.last_chatter_broadcast = now;
                    }
                }
                TranscriptEvent::FocusUpdated { focus } => {
                    self.agg.focus_summary = focus;
                    self.agg.mark_live_agy_state(true, false, false);
                    if self.bubble.is_none()
                        && now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(12)
                        && self.speak("FocusUpdated", false)
                    {
                        self.last_chatter_broadcast = now;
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
                    if self.bubble.is_none()
                        && now.duration_since(self.last_chatter_broadcast) >= Duration::from_secs(12)
                        && self.speak("ToolActivity", false)
                    {
                        self.last_chatter_broadcast = now;
                    }
                }
                TranscriptEvent::FileTouched {
                    tool_name,
                    file_path,
                } => {
                    self.agg.record_transcript_file(&tool_name, &file_path);
                    self.agg.mark_live_agy_state(true, false, false);
                }
                TranscriptEvent::TurnCompleted { tool_count } => {
                    self.last_transcript_turn_done_at = now;
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress);
                    self.agg.turn_tool_count = tool_count;
                    // Always refresh quota outside speech/hook dedup cooldown!
                    let proxy = self.proxy.clone();
                    self.quota.maybe_refresh(false, move |q| {
                        let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
                    });
                    if now.duration_since(self.last_stop_hook_at) > Duration::from_secs(4) {
                        self.agg.mark_live_agy_state(false, false, true);
                        if tool_count >= 6 {
                            self.puppet.trigger_mesh_override("proud", 3.6, Some("spin"));
                        } else {
                            self.puppet.trigger_mesh_override("happy", 2.6, Some("hop"));
                            self.puppet.trigger_soft_bounce(-1.6);
                        }
                        if now.duration_since(self.last_alert_broadcast) >= Duration::from_secs(3) {
                            let ev_name = if tool_count >= 6 {
                                "TurnDoneBig"
                            } else {
                                "AgyTurnDone"
                            };
                            if self.speak(ev_name, false) {
                                self.last_alert_broadcast = now;
                            }
                        }
                    }
                }
                TranscriptEvent::TurnErrored { detail } => {
                    self.last_transcript_turn_done_at = now;
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress);
                    if now.duration_since(self.last_stop_hook_at) > Duration::from_secs(4) {
                        self.agg.turn_started_at = None;
                        self.agg.run_phase = RunPhase::Error;
                        if now.duration_since(self.last_error_event_at) >= Duration::from_secs(2) {
                            self.last_error_event_at = now;
                            self.agg.record_transcript_error(&detail);
                            if self.agg.posture != PetPosture::Dragged {
                                self.agg.activity = PetActivity::ErrorShock;
                                self.agg.expression = Expression::Pout;
                                self.agg.activity_until = Some(now + Duration::from_secs(4));
                            }
                            self.puppet.trigger_soft_bounce(-1.8);
                            if self.speak("StopError", false) {
                                self.last_alert_broadcast = now;
                            }
                        }
                    }
                }
                TranscriptEvent::TurnCanceled => {
                    self.last_transcript_turn_done_at = now;
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress);
                    if now.duration_since(self.last_stop_hook_at) > Duration::from_secs(4) {
                        self.agg.turn_started_at = None;
                        self.agg.run_phase = RunPhase::Canceled;
                        if self.agg.posture != PetPosture::Dragged {
                            self.agg.activity = PetActivity::Idle;
                            self.agg.expression = Expression::Calm;
                            self.agg.activity_until = None;
                        }
                        self.speak("StopCanceled", false);
                    }
                }
            }
        }
    }

    fn handle_hook(&mut self, payload: HookPayload) {
        // Isolate subagent hooks completely so they never pollute the parent session's state or speech.
        if payload.is_subagent() {
            return;
        }
        let kind = payload.kind();
        let now = Instant::now();

        let eff_session = payload.effective_session_id().to_string();
        if !eff_session.is_empty() && eff_session != self.agg.active_session_key() {
            self.bubble_queue.clear();
            self.agg.switch_session(&eff_session);
        }

        // Classify Stop BEFORE mutating timestamps or clearing progress bubbles.
        if kind == HookEventKind::Stop && classify_stop_outcome(&payload) == StopOutcome::Continuing
        {
            let _ = self.agg.ingest_hook(&payload);
            return;
        }

        // Record stop dedup stamp BEFORE any transcript sync so Stop never double-fires!
        if kind == HookEventKind::Stop {
            self.last_stop_hook_at = now;
        }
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
                if kind == HookEventKind::Stop {
                    self.bubble_queue
                        .retain(|q| q.category != BubbleCategory::Progress);
                }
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
            let p_norm = normalize_session_path(&p);
            let same_path = self
                .watched_transcript_path
                .as_ref()
                .is_some_and(|w| normalize_session_path(w) == p_norm);
            if !same_path {
                let _ = self.telemetry_tx.send(TelemetryCmd::HintPath {
                    path: p,
                    emit_events: false,
                });
            } else {
                let _ = self.telemetry_tx.send(TelemetryCmd::SyncMetricsOnly);
            }
        }

        let dup_err = kind == HookEventKind::PostToolUse
            && !payload.error.as_deref().unwrap_or("").trim().is_empty()
            && now.duration_since(self.last_error_event_at) < Duration::from_secs(2);
        let dup_stop = kind == HookEventKind::Stop
            && now.duration_since(self.last_transcript_turn_done_at) <= Duration::from_secs(4);
        let ev_str = self.agg.ingest_hook(&payload);
        if dup_err || (dup_stop && ev_str == "StopError") {
            self.agg.error_streak = prev_err;
        }
        match kind {
            HookEventKind::PostToolUse if self.agg.error_streak > 0 && !dup_err => {
                self.last_error_event_at = now;
                if prev_err == 0 || self.agg.activity != prev_activity {
                    self.puppet.trigger_soft_bounce(-1.8);
                }
                self.speak(&ev_str, false);
            }
            HookEventKind::Stop => {
                if ev_str == "StopContinuing" {
                    return;
                }
                if !dup_stop {
                    if ev_str == "Stop" && prev_activity != PetActivity::Happy {
                        self.puppet.trigger_soft_bounce(-1.6);
                    } else if ev_str == "StopError" {
                        self.last_error_event_at = now;
                        self.puppet.trigger_soft_bounce(-1.8);
                    }
                    self.speak(&ev_str, false);
                }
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
        self.save_config();
        self._tray.sync_config_checks(
            &self.config,
            self.click_through_active(),
            self.config.resolved_lang(),
        );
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
            self.clear_stroll();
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
                match self.platform.focus_antigravity() {
                    FocusResult::Focused => {
                        self.speak_or_fallback(
                            "FocusAgyOk",
                            i18n::fallback_focus_agy(true, lang),
                            3,
                        );
                    }
                    FocusResult::FoundButDenied => {
                        self.show_custom_bubble_policy(
                            i18n::fallback_focus_agy_denied(lang),
                            4,
                            BubblePolicy::BypassMute,
                        );
                    }
                    FocusResult::NotFound => {
                        self.speak_or_fallback(
                            "FocusAgyMissing",
                            i18n::fallback_focus_agy(false, lang),
                            4,
                        );
                    }
                }
            }
            QuickAction::ToggleRings => {
                let next = self.config.resolved_hud_mode().next();
                self.set_hud_mode(next);
            }
            QuickAction::ToggleSleep => {
                self.menu_open = false;
                self.cancel_idle_play(Instant::now());
                let ev = self.agg.toggle_sleep();
                if ev == "Sleep" && self.agg.is_side_peeking() {
                    let mut moved_to_top = false;
                    if let (Some(hwnd), Some(side)) = (self.perched_hwnd, self.side_peek_edge) {
                        if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                            let sf = self
                                .window
                                .as_ref()
                                .map(|w| w.scale_factor() as f32)
                                .unwrap_or(1.0);
                            let headroom = self.headroom_px(sf);
                            let wa = self
                                .platform
                                .monitor_work_area_for_point((rect.left + rect.right) / 2, rect.top);
                            if rect.width() >= 220 && rect.top >= wa.top + headroom {
                                let rel_x = match side {
                                    SideEdge::Left => 72,
                                    SideEdge::Right => (rect.width() - 72).max(72),
                                };
                                self.agg.posture = PetPosture::PerchedWindow;
                                self.side_peek_edge = None;
                                self.side_peek_cursor_near = false;
                                self.last_perch_rect = Some(rect);
                                self.perch_rel_x = rel_x;
                                self.perch_anchor_x = rel_x;
                                self.stroll_rel_x_f = rel_x as f32;
                                self.clear_stroll();
                                let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                                let seat_y_phys = (PET_SEAT_Y * sf).round() as i32;
                                let raw_x = rect.left + rel_x - pet_x_phys;
                                let raw_y = rect.top - seat_y_phys;
                                let (cx, cy) = self.clamp_window_pos(raw_x, raw_y, sf);
                                if let Some(win) = &self.window {
                                    win.set_outer_position(PhysicalPosition::new(cx, cy));
                                }
                                let bounds = Self::pet_screen_bounds(
                                    cx + pet_x_phys,
                                    cy + seat_y_phys,
                                    sf,
                                );
                                self.sync_perch_z_throttled(hwnd, bounds, Instant::now());
                                moved_to_top = true;
                            }
                        }
                    }
                    if !moved_to_top {
                        self.snap_to_corner(false);
                    }
                }
                if ev == "Wake" {
                    self.puppet.trigger_bounce(-1.8);
                }
                self.speak(&ev, true);
            }
            QuickAction::SaySomething => {
                self.menu_open = false;
                self.cancel_idle_play(Instant::now());
                self.agg.last_activity = Instant::now();
                self.puppet.trigger_mesh_override("gift", 1.8, Some("hop"));
                self.puppet.trigger_bounce(-1.8);
                self.speak_policy("UserClick", true, BubblePolicy::BypassMute);
            }
            QuickAction::QuitApp => {
                self.begin_farewell();
            }
        }
    }

    fn switch_pack(&mut self, pack_id: &str) -> bool {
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
        // Transactional load: assets AND dialogue must succeed before mutating state or config!
        let (pack_source, manifest, mut new_assets, new_dialogue) =
            match load_pack_bundle(&target_path, &self.config, lang, false) {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!("Failed to switch pack {pack_id}: {e}");
                    self.show_custom_bubble_policy(
                        i18n::fallback_switch_pack_err(&e, lang),
                        4,
                        BubblePolicy::BypassMute,
                    );
                    return false;
                }
            };

        let resolved_id = manifest
            .as_ref()
            .map(|m| m.id.clone())
            .unwrap_or_else(|| pack_id.to_string());
        self.config.active_pack = resolved_id.clone();
        self.config.assets_dir = None;
        self.save_config();

        if let Some(r) = &mut self.renderer {
            r.clear_mesh_textures();
            r.upload_character_pack_in_place(&mut new_assets.textures);
        }
        new_assets.release_cpu_rgba();
        self.ui_raster
            .reload_skin(&pack_source, new_assets.rig.ui.as_ref());
        self.puppet = PuppetController::new(&new_assets);
        self.assets = new_assets;
        self.dialogue = new_dialogue;
        self.agg.active_outfit.clear();
        self.sync_active_outfit();

        if self.agg.is_side_peeking() && !self.assets.supports_side_peek() {
            self.snap_to_corner(false);
        }

        let pack_icon_rel = manifest
            .as_ref()
            .map(|m| m.icon.as_str())
            .unwrap_or("icon.png");
        let display_name = manifest
            .as_ref()
            .map(|m| m.display_name(lang).to_string())
            .unwrap_or_else(|| resolved_id.clone());
        self._tray.update_pack_identity(
            &pack_source,
            pack_icon_rel,
            &self.config,
            &display_name,
            lang,
        );
        self._tray
            .sync_config_checks(&self.config, self.click_through_active(), lang);
        self.menu_open = false;
        self.cancel_idle_play(Instant::now());
        self.bubble = None;
        self.bubble_queue.clear();
        self.trigger_greeting_pose();
        self.puppet.trigger_bounce(-1.6);
        if !self.speak("SessionStart", true) {
            self.show_custom_bubble_policy(
                i18n::fallback_switch_pack_ok(&display_name, lang),
                4,
                BubblePolicy::Normal,
            );
        }
        true
    }

    fn switch_language(&mut self, setting: LangSetting) {
        let lang = setting.resolve();
        let pack_path = self.config.resolve_pack_dir();
        let pack_source = match PackSource::open(&pack_path) {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!("Failed to open active pack for language switch: {err}");
                self.show_custom_bubble_policy(
                    i18n::fallback_switch_pack_err(&err, lang),
                    4,
                    BubblePolicy::BypassMute,
                );
                return;
            }
        };
        let manifest = load_pack_manifest(&pack_source).ok();
        let display_name = manifest
            .as_ref()
            .map(|m| m.display_name(lang).to_string())
            .unwrap_or_else(|| self.config.active_pack.clone());
        let candidates = manifest
            .as_ref()
            .map(|m| m.dialogue_candidates(lang))
            .unwrap_or_default();
        let primary_rel = manifest.as_ref().and_then(|m| m.dialogue_for(lang));
        let new_dialogue = match DialogueEngine::load_from_pack_for_lang_with_candidates(
            &pack_source,
            primary_rel,
            &candidates,
            self.config.dialogue_path.as_deref(),
            &self.config.resolve_default_dialogue_path_for(lang),
            lang,
        ) {
            Ok(d) => d,
            Err(err) => {
                tracing::warn!("Failed to load dialogue for language {lang:?}: {err}");
                self.show_custom_bubble_policy(
                    i18n::fallback_dialogue_syntax_error(lang),
                    4,
                    BubblePolicy::BypassMute,
                );
                return;
            }
        };

        self.config.language = setting;
        self.save_config();
        self.ui_raster.set_lang(lang);
        self.dialogue = new_dialogue;
        self._tray
            .apply_language(lang, setting, &self.config, &display_name);
        self._tray
            .sync_config_checks(&self.config, self.click_through_active(), lang);
        self.menu_open = false;
        self.bubble = None;
        self.bubble_queue.clear();
        self.puppet.trigger_bounce(-1.4);
        self.speak_or_fallback(
            "SessionStart",
            i18n::fallback_lang_switched(lang),
            4,
        );
    }

    fn handle_tray_action(&mut self, action: TrayAction, _event_loop: &ActiveEventLoop) {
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
                self.save_config();
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
                if !self.agg.is_window_attached() {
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
            TrayAction::SetHudMode(mode) => {
                self.set_hud_mode(mode);
            }
            TrayAction::ToggleMuteBubbles => {
                self.config.mute_bubbles = !self.config.mute_bubbles;
                self.save_config();
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
                if self.config.mute_bubbles {
                    self.bubble = None;
                    self.bubble_queue.clear();
                } else {
                    self.puppet.trigger_speech_gesture(SpeechGesture::TailSwish);
                    self.show_custom_bubble_policy(
                        i18n::fallback_mute_bubbles(false, lang),
                        3,
                        BubblePolicy::Normal,
                    );
                }
            }
            TrayAction::TogglePrivacyMode => {
                self.config.privacy_mode = !self.config.privacy_mode;
                self.agg.privacy_mode = self.config.privacy_mode;
                self.save_config();
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
                self.show_custom_bubble_policy(
                    i18n::fallback_privacy_mode(self.config.privacy_mode, lang),
                    3,
                    BubblePolicy::Normal,
                );
            }
            TrayAction::ToggleClickThrough => {
                if self.click_through_active() {
                    self.click_through_until = None;
                } else {
                    self.click_through_until =
                        Some(Instant::now() + Duration::from_secs(CLICK_THROUGH_SECS));
                    self.cancel_active_drag();
                    self.menu_open = false;
                    self.last_hittest = false;
                    if let Some(w) = &self.window {
                        let _ = w.set_cursor_hittest(false);
                    }
                }
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
                self.show_custom_bubble_policy(
                    i18n::fallback_click_through(self.click_through_active(), lang),
                    3,
                    BubblePolicy::Normal,
                );
            }
            TrayAction::TogglePerch => {
                self.config.enable_window_perch = !self.config.enable_window_perch;
                if !self.config.enable_window_perch {
                    let gliding_to_win = self.idle_play.as_ref().is_some_and(|p| {
                        matches!(
                            p.spot.kind,
                            IdlePlaySpotKind::WindowTop(_)
                                | IdlePlaySpotKind::WindowSide(_, _)
                                | IdlePlaySpotKind::WindowButtons(_)
                                | IdlePlaySpotKind::WindowTitle(_)
                        )
                    });
                    if self.agg.is_window_attached() || gliding_to_win {
                        self.snap_to_corner(false);
                    }
                }
                self.save_config();
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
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
                self.save_config();
                self._tray
                    .sync_config_checks(&self.config, self.click_through_active(), lang);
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
            TrayAction::RescanPacks => {
                let search_dirs = self.config.pack_search_dirs();
                let count = self._tray.refresh_packs(&search_dirs, &self.config, lang);
                self.show_custom_bubble_policy(
                    i18n::fallback_rescan_packs(count, lang),
                    3,
                    BubblePolicy::Normal,
                );
            }
            TrayAction::ReloadDialogue => {
                let search_dirs = self.config.pack_search_dirs();
                let _ = self._tray.refresh_packs(&search_dirs, &self.config, lang);
                if self.dialogue.force_reload() {
                    self.bubble = None;
                    self.bubble_queue.clear();
                    self.speak_or_fallback(
                        "DialogueReloaded",
                        i18n::fallback_dialogue_reloaded(false, lang),
                        4,
                    );
                } else {
                    self.show_custom_bubble_policy(
                        i18n::fallback_dialogue_syntax_error(lang),
                        4,
                        BubblePolicy::BypassMute,
                    );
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
            TrayAction::SwitchPack(pack_id) => {
                let _ = self.switch_pack(&pack_id);
            }
            TrayAction::SwitchPackOutfit(pack_id, outfit) => {
                if self.config.active_pack != pack_id && !self.switch_pack(&pack_id) {
                    return;
                }
                let active_pack = self.config.active_pack.clone();
                self.config.set_outfit_for_pack(&active_pack, outfit.clone());
                self.save_config();
                self.sync_active_outfit();
                self._tray.sync_pack_menu(&self.config, lang);
                self.puppet.trigger_bounce(-1.5);
                let has_model_outfits = self.assets.rig.has_named_outfits();
                let display_name = self
                    .assets
                    .rig
                    .find_outfit(&self.agg.active_outfit)
                    .map(|o| o.display_name(lang).to_string());
                if !self.speak("OutfitSwitched", true) {
                    self.show_custom_bubble_policy(
                        i18n::fallback_outfit_switched_named(
                            &outfit,
                            display_name.as_deref(),
                            has_model_outfits,
                            lang,
                        ),
                        4,
                        BubblePolicy::Normal,
                    );
                }
            }
            TrayAction::SwitchLanguage(setting) => {
                self.switch_language(setting);
            }
            TrayAction::Quit => {
                self.begin_farewell();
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

    fn poll_cursor_interaction(&mut self, now: Instant) -> bool {
        let mut drag_cancelled = false;
        let can_cancel_unmoved = self
            .drag_last_sample_at
            .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(250));
        if self.drag_active
            && (self.drag_moved || can_cancel_unmoved)
            && !self.platform.is_primary_mouse_down()
        {
            self.cancel_active_drag();
            drag_cancelled = true;
        }
        if self.click_through_active() {
            let mut changed = drag_cancelled;
            self.pressed_menu_action = None;
            if self.hovered_action.take().is_some() {
                changed = true;
            }
            if self.hud_hover_shown {
                self.hud_hover_shown = false;
                changed = true;
            }
            self.hud_hover_enter_at = None;
            self.hud_hover_last_inside_at = None;
            if self.last_hittest {
                self.last_hittest = false;
                if let Some(win) = &self.window {
                    let _ = win.set_cursor_hittest(false);
                }
                changed = true;
            }
            return changed;
        }

        let prev_hover = self.hovered_action;
        let prev_hud_shown = self.hud_hover_shown;
        let prev_hittest = self.last_hittest;
        let prev_enter_some = self.hud_hover_enter_at.is_some();
        let mut headpat_fired = false;

        let local_cursor = self.local_cursor_pos();
        let hud_mode = self.config.resolved_hud_mode();
        let layout = self.last_layout;
        let bubble_rect = self.last_bubble_rect;

        let mut is_hit = self.drag_active || self.pressed_menu_action.is_some();
        let mut new_hover = None;
        let mut cursor_on_pet = false;
        let mut cursor_on_hud = false;
        if let Some([lx, ly]) = local_cursor {
            if lx >= 0.0 && ly >= 0.0 && lx <= WINDOW_W as f32 && ly <= WINDOW_H as f32 {
                let pet_zone = self.puppet.hit_test(&self.assets, lx, ly);
                cursor_on_pet =
                    pet_zone != PetHitZone::None && !self.drag_active && !self.menu_open;
                if pet_zone == PetHitZone::Head
                    && !self.drag_active
                    && !self.agg.is_sleeping()
                    && self.headpat_detector.feed(lx, now)
                {
                    headpat_fired = true;
                    self.cancel_idle_play(now);
                    let ev = self.agg.record_headpat();
                    if ev == "PokeCoax" {
                        self.puppet.trigger_mesh_override("coaxed", 3.6, Some("nod"));
                        self.puppet.trigger_cutout_poke("PokeCoax");
                    }
                    self.puppet.trigger_headpat();
                    self.speak(&ev, true);
                }

                let in_menu = self.menu_open && layout.menu_rect.contains(lx, ly);
                if self.menu_open {
                    new_hover = OverlayUiRasterizer::menu_hit_test(layout.menu_rect, lx, ly);
                }
                let in_bubble = bubble_rect.map(|r| r.contains(lx, ly)).unwrap_or(false);
                let in_hud = self.hud_alpha > 0.25
                    && self.ui_raster.cached_hud().is_some()
                    && layout.hud_rect.contains(lx, ly);
                cursor_on_hud = self.hud_hover_shown && in_hud && !self.drag_active;

                if pet_zone != PetHitZone::None || in_menu || in_bubble || in_hud {
                    is_hit = true;
                }
            }
        }
        self.hovered_action = new_hover;

        if hud_mode == HudDisplayMode::Hover {
            if cursor_on_pet || cursor_on_hud {
                self.hud_hover_last_inside_at = Some(now);
                if !self.hud_hover_shown {
                    let entered = *self.hud_hover_enter_at.get_or_insert(now);
                    if now.duration_since(entered) >= Duration::from_millis(420) {
                        self.hud_hover_shown = true;
                    }
                }
            } else {
                self.hud_hover_enter_at = None;
                if self.hud_hover_shown
                    && self
                        .hud_hover_last_inside_at
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(550))
                {
                    self.hud_hover_shown = false;
                }
            }
        } else {
            self.hud_hover_enter_at = None;
            self.hud_hover_last_inside_at = None;
            self.hud_hover_shown = false;
        }

        if is_hit != self.last_hittest {
            self.last_hittest = is_hit;
            if let Some(win) = &self.window {
                let _ = win.set_cursor_hittest(is_hit);
            }
        }

        drag_cancelled
            || headpat_fired
            || self.hovered_action != prev_hover
            || self.hud_hover_shown != prev_hud_shown
            || self.last_hittest != prev_hittest
            || self.hud_hover_enter_at.is_some() != prev_enter_some
    }

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 1.0);
        let dt = raw_dt.min(0.15);
        self.last_frame = now;
        self.motion_clock += raw_dt;

        if let Some(until) = self.click_through_until {
            if now >= until {
                self.click_through_until = None;
                self._tray
                    .sync_config_checks(&self.config, false, self.config.resolved_lang());
            }
        }

        if self.dialogue.reload_if_changed() {
            self.bubble = None;
            self.bubble_queue.clear();
            let lang = self.config.resolved_lang();
            self.speak_or_fallback(
                "DialogueReloaded",
                i18n::fallback_dialogue_reloaded(true, lang),
                3,
            );
        }

        if now.duration_since(self.last_quota_recompute) >= Duration::from_secs(30) {
            self.last_quota_recompute = now;
            self.agg.recompute_quota_reset_soon(Utc::now());
            self.maybe_announce_quota_reset_soon(false);
        }

        // Silent automatic sleep transition (detach side-peek so sleep_corner never hangs on a side edge)
        if self.agg.tick_timers(IDLE_SLEEP_SECS).is_some() {
            if self.agg.is_side_peeking() {
                self.snap_to_corner(false);
            } else {
                self.idle_play = None;
                self.window_fall = None;
                self.clear_stroll();
            }
        }

        // Context-aware ambient state commentary (multi-session, high context, long run, long session, Friday evening, idle ponder)
        if !self.config.mute_bubbles && !self.agg.is_sleeping() && self.bubble.is_none() {
            let now_local = Local::now();
            if self.agg.has_ctx_data
                && self.agg.ctx_pct >= 0.75
                && self.agg.activity == PetActivity::Working
                && now.duration_since(self.last_ctx_high_alert) >= Duration::from_secs(1800)
            {
                if self.speak("ContextHigh", false) {
                    self.last_ctx_high_alert = now;
                    self.puppet.trigger_mesh_override("oops", 2.2, Some("flop"));
                }
            } else if self.agg.activity == PetActivity::Working
                && self.agg.active_sessions >= 3
                && now.duration_since(self.last_multi_session_alert) >= Duration::from_secs(600)
            {
                if self.speak("MultiSessionSwamped", false) {
                    self.last_multi_session_alert = now;
                }
            } else if self.agg.activity == PetActivity::Working
                && self.agg.active_sessions == 2
                && now.duration_since(self.last_multi_session_alert) >= Duration::from_secs(900)
            {
                if self.speak("MultiSessionBusy", false) {
                    self.last_multi_session_alert = now;
                }
            } else if self.agg.activity == PetActivity::Working
                && self
                    .agg
                    .turn_started_at
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(95))
                && now.duration_since(self.last_long_run_alert) >= Duration::from_secs(480)
            {
                if self.speak("LongRun", false) {
                    self.last_long_run_alert = now;
                }
            } else if is_friday_evening(now_local.date_naive(), now_local.hour())
                && now.duration_since(self.last_friday_alert) >= Duration::from_secs(21600)
            {
                if self.speak("FridayEvening", false) {
                    self.last_friday_alert = now;
                    self.puppet.trigger_mesh_override("happy", 3.0, Some("hop"));
                }
            } else if now.duration_since(self.agg.session_started_at) >= Duration::from_secs(5400)
                && now.duration_since(self.last_long_session_alert) >= Duration::from_secs(5400)
            {
                if self.speak("LongSession", false) {
                    self.last_long_session_alert = now;
                    self.puppet.trigger_mesh_override("stretch", 3.2, Some("pop"));
                }
            } else if self.agg.activity == PetActivity::Idle
                && now.duration_since(self.last_ambient_quip) >= Duration::from_secs(240)
            {
                if self.speak("IdleTick", false) {
                    self.last_ambient_quip = now;
                    self.puppet.trigger_mesh_override("hum", 4.5, Some("lookAround"));
                }
            }
        }

        // Silent background quota refresh when idle (never speaks unprompted)
        if now.duration_since(self.idle_quip_timer) > Duration::from_secs(95) {
            self.idle_quip_timer = now;
            let proxy = self.proxy.clone();
            self.quota.maybe_refresh(false, move |q| {
                let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
            });
        }

        // Typewriter reveal + hover-pause + validated queued speech bubbles
        let bubble_hovered = self
            .local_cursor_pos()
            .zip(self.last_bubble_rect)
            .is_some_and(|([lx, ly], r)| r.contains(lx, ly));
        if let Some(b) = &mut self.bubble {
            if b.advance(raw_dt, now, bubble_hovered) {
                self.bubble = None;
            }
        }
        if self.bubble.is_none() && !self.agg.is_sleeping() {
            while let Some(next) = self.bubble_queue.pop_front() {
                if now >= next.expires_at {
                    continue;
                }
                if !next.session_key.is_empty() && next.session_key != self.agg.active_session_key()
                {
                    continue;
                }
                if next.category == BubbleCategory::Progress
                    && self.agg.run_phase != RunPhase::Running
                {
                    continue;
                }
                if next.event_kind == "WaitingUserInput"
                    && self.agg.run_phase != RunPhase::WaitingInput
                {
                    continue;
                }
                if let Some(p) = &next.pending_commit {
                    self.dialogue.commit_utterance(p, now);
                }
                if let Some(expr) = next.expr {
                    if self.agg.posture != PetPosture::Dragged {
                        self.agg.expression = expr;
                    }
                }
                if self.agg.posture != PetPosture::Dragged {
                    if let Some(g) = next.gesture {
                        self.puppet.trigger_speech_gesture(g);
                    }
                }
                self.bubble = Some(BubbleState::new(
                    next.text,
                    next.event_kind,
                    next.override_secs,
                    now,
                ));
                break;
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
                            if !matches!(self.agg.activity, PetActivity::Working | PetActivity::Happy)
                                && !(self.agg.activity == PetActivity::ErrorShock
                                    && self.agg.activity_until.is_some())
                            {
                                self.agg.expression = Expression::Pout;
                            }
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
                        if self.agg.activity == PetActivity::ErrorShock
                            && self.agg.activity_until.is_some()
                        {
                            // Preserve active hook/transcript ErrorShock on landing.
                        } else if self.agg.run_phase == RunPhase::Running {
                            self.agg.activity = PetActivity::Working;
                            self.agg.expression = Expression::Serious;
                        } else if matches!(
                            self.agg.activity,
                            PetActivity::Idle | PetActivity::Strolling | PetActivity::Playing
                        ) || (self.agg.activity == PetActivity::ErrorShock
                            && self.agg.activity_until.is_none())
                        {
                            self.agg.activity = PetActivity::Idle;
                            self.agg.expression = Expression::Smile;
                        }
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
            let hud_showing = self.hud_alpha > 0.5
                && !self.agg.is_side_peeking()
                && self.ui_raster.cached_hud().is_some();
            let roll: u8 = rand::thread_rng().gen_range(0..100);
            if !self.config.autonomous_idle_play {
                if roll < 30 && hud_showing {
                    let _ = self.start_hud_tinker(false, None);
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
                    let _ = self.start_hud_tinker(false, None);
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
                    let min_side_margin = self.min_side_margin_px(sf);
                    let supports_side = self.assets.supports_side_peek();
                    let candidates: Vec<IdlePlaySpot> = self
                        .platform
                        .discover_idle_play_spots(
                            pet_sx,
                            seat_sy,
                            self.self_hwnd,
                            self.config.enable_window_perch,
                            headroom,
                            min_side_margin,
                        )
                        .into_iter()
                        .filter(|s| {
                            supports_side || !matches!(s.kind, IdlePlaySpotKind::WindowSide(_, _))
                        })
                        .filter(|s| (s.seat_x - pet_sx).abs() + (s.seat_y - seat_sy).abs() >= 48)
                        .collect();

                    if !candidates.is_empty() {
                        let pick_idx = rand::thread_rng()
                            .gen_range(0..candidates.len())
                            .wrapping_add(self.idle_play_seq)
                            % candidates.len();
                        self.idle_play_seq = self.idle_play_seq.wrapping_add(1);
                        let spot = candidates[pick_idx];
                        let (target_wx, target_wy) = if let IdlePlaySpotKind::WindowSide(hwnd, _) =
                            spot.kind
                        {
                            let raw_wx = spot.seat_x - (PET_ANCHOR_X * sf).round() as i32;
                            let desired_sy = if let Some(rect) =
                                self.platform.tracked_window_rect(hwnd)
                            {
                                self.clamp_side_peek_anchor_y(rect, spot.seat_y, sf).0
                            } else {
                                spot.seat_y
                            };
                            let raw_wy = desired_sy - ((PET_SEAT_Y - 86.0) * sf).round() as i32;
                            (raw_wx, raw_wy)
                        } else {
                            let raw_wx = spot.seat_x - (PET_ANCHOR_X * sf).round() as i32;
                            let raw_wy = spot.seat_y - (PET_SEAT_Y * sf).round() as i32;
                            self.clamp_window_pos(raw_wx, raw_wy, sf)
                        };
                        let dx_f = (target_wx - wp.x) as f32;
                        let dy_f = (target_wy - wp.y) as f32;
                        let dist = dx_f.hypot(dy_f) / sf.max(0.5);
                        let duration = (dist / 260.0).clamp(0.75, 1.65);
                        let move_dir = if dx_f.abs() > 8.0 { dx_f.signum() } else { 1.0 };

                        let prev_perched = self.perched_hwnd;
                        let glide_z_hwnd = match spot.kind {
                            IdlePlaySpotKind::WindowTop(hwnd)
                            | IdlePlaySpotKind::WindowSide(hwnd, _)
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
                        self.side_peek_edge = None;
                        self.side_peek_cursor_near = false;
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
        let mut arrived_side_peek = false;
        let mut clear_idle_play = false;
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
                            | IdlePlaySpotKind::WindowSide(_, _)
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
                        if let IdlePlaySpotKind::WindowSide(hwnd, side) = spot.kind {
                            if self.config.enable_window_perch && self.assets.supports_side_peek() {
                                if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                                    self.perched_hwnd = Some(hwnd);
                                    self.last_perch_rect = Some(rect);
                                    self.side_peek_edge = Some(side);
                                    let arrive_sf = self
                                        .window
                                        .as_ref()
                                        .map(|w| w.scale_factor() as f32)
                                        .unwrap_or(1.0);
                                    let (_, rel_y) = Self::clamp_side_peek_anchor_y_with(
                                        self.platform.as_ref(),
                                        rect,
                                        spot.seat_y,
                                        arrive_sf,
                                    );
                                    self.side_peek_rel_y = rel_y;
                                    self.side_peek_cursor_near = false;
                                    self.agg.posture = match side {
                                        SideEdge::Left => PetPosture::SidePeekLeft,
                                        SideEdge::Right => PetPosture::SidePeekRight,
                                    };
                                    if matches!(
                                        self.agg.activity,
                                        PetActivity::Idle | PetActivity::Strolling | PetActivity::Playing
                                    ) {
                                        self.agg.activity = PetActivity::Idle;
                                        self.agg.expression = Expression::Shy;
                                    }
                                    self.puppet.trigger_soft_bounce(-1.6);
                                    arrived_side_peek = true;
                                    clear_idle_play = true;
                                    arrived_perch = true;
                                }
                            }
                        } else if let Some(hwnd) = match spot.kind {
                            IdlePlaySpotKind::WindowTop(h)
                            | IdlePlaySpotKind::WindowButtons(h)
                            | IdlePlaySpotKind::WindowTitle(h) => Some(h),
                            _ => None,
                        } {
                            if self.config.enable_window_perch {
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
                                        win_y + (PET_SEAT_Y * sf).round() as i32,
                                        win_x,
                                        win_y,
                                        sf,
                                        hud_rect_for_glide,
                                    );
                                    glide_z_sync = Some((hwnd, bounds));
                                    arrived_perch = true;
                                }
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
                        if !matches!(spot.kind, IdlePlaySpotKind::WindowSide(_, _)) {
                            if matches!(
                                self.agg.activity,
                                PetActivity::Idle | PetActivity::Strolling | PetActivity::Playing
                            ) {
                                self.agg.activity = PetActivity::Playing;
                                self.agg.expression = match spot.kind {
                                    IdlePlaySpotKind::WindowButtons(_) => Expression::Jitome,
                                    IdlePlaySpotKind::WindowTitle(_) => Expression::Starry,
                                    _ => Expression::WinkLaugh,
                                };
                            }
                            self.puppet.trigger_soft_bounce(if arrived_perch { -2.0 } else { -1.8 });
                        }
                        if !arrived_side_peek {
                            play.phase = IdlePlayPhase::Playing {
                                until: now + Duration::from_secs(7),
                            };
                        }
                    }
                }
                IdlePlayPhase::Playing { until } => {
                    if now >= *until {
                        self.idle_play = None;
                        if self.agg.activity == PetActivity::Playing {
                            self.agg.activity = PetActivity::Idle;
                            self.agg.expression = Expression::Smile;
                        }
                        self.next_idle_play_at = now + Duration::from_secs(52);
                        if !self.agg.is_window_attached() {
                            self.platform
                                .set_always_on_top(self.self_hwnd, self.config.always_on_top);
                        }
                    }
                }
            }
        }
        if clear_idle_play {
            self.idle_play = None;
        }
        if arrived_side_peek {
            self.speak("SidePeekAttach", false);
            self.next_idle_play_at = now + Duration::from_secs(75);
        }
        if let Some((zh, bounds)) = glide_z_sync {
            occluded_now = self.sync_perch_z_throttled(zh, bounds, now);
        }

        // Optional: follow foreground active window if user opted in (paused in Stay-Put mode)
        if self.config.follow_active_window
            && self.config.autonomous_idle_play
            && self.config.enable_window_perch
            && !self.drag_active
            && !self.menu_open
            && self.idle_play.is_none()
            && self.window_fall.is_none()
            && self.leaving_started_at.is_none()
            && !self.agg.is_sleeping()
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
                    self.side_peek_edge = None;
                    self.side_peek_cursor_near = false;
                    self.perch_rel_x = (target.rect.width() * 3 / 4).clamp(72, target.rect.width() - 72);
                    self.perch_anchor_x = self.perch_rel_x;
                    self.stroll_rel_x_f = self.perch_rel_x as f32;
                    self.clear_stroll();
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
                    occluded_now = self.sync_perch_z_throttled(target.hwnd_raw, bounds, now);
                    self.puppet.trigger_bounce(-2.0);
                }
            }
        }

        // Keep perched/side-peeking pet locked onto its target window + shake / stroll / sprint-bonk
        if self.agg.is_side_peeking() && !self.drag_active && self.leaving_started_at.is_none() {
            if !self.assets.supports_side_peek() {
                self.snap_to_corner(false);
            } else if let (Some(hwnd), Some(mut side)) = (self.perched_hwnd, self.side_peek_edge) {
                if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                    self.last_perch_rect = Some(rect);
                    let sf_cur = self
                        .window
                        .as_ref()
                        .map(|w| w.scale_factor() as f32)
                        .unwrap_or(1.0);
                    let wa = self.platform.monitor_work_area_for_point(
                        (rect.left + rect.right) / 2,
                        rect.top + self.side_peek_rel_y,
                    );
                    let min_margin = self.min_side_margin_px(sf_cur);
                    let left_space = rect.left - wa.left;
                    let right_space = wa.right - rect.right;
                    let cur_ok = match side {
                        SideEdge::Left => left_space >= min_margin,
                        SideEdge::Right => right_space >= min_margin,
                    };
                    let mut detached = false;
                    if !cur_ok {
                        let (opp, opp_ok) = match side {
                            SideEdge::Left => (SideEdge::Right, right_space >= min_margin),
                            SideEdge::Right => (SideEdge::Left, left_space >= min_margin),
                        };
                        if opp_ok {
                            side = opp;
                            self.side_peek_edge = Some(opp);
                            self.agg.posture = match opp {
                                SideEdge::Left => PetPosture::SidePeekLeft,
                                SideEdge::Right => PetPosture::SidePeekRight,
                            };
                        } else {
                            self.side_peek_edge = None;
                            self.side_peek_cursor_near = false;
                            self.start_window_fall(now);
                            detached = true;
                        }
                    }

                    if !detached {
                        let (win_x, win_y, pet_sx_now, mid_sy_now, sf_now) = if let Some(win) = &self.window {
                            let sf = win.scale_factor() as f32;
                            let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                            let mid_y_phys = ((PET_SEAT_Y - 86.0) * sf).round() as i32;
                            let anchor_sx = match side {
                                SideEdge::Left => rect.left,
                                SideEdge::Right => rect.right,
                            };
                            let (anchor_sy, clamped_rel_y) =
                                self.clamp_side_peek_anchor_y(rect, rect.top + self.side_peek_rel_y, sf);
                            self.side_peek_rel_y = clamped_rel_y;
                            let raw_wx = anchor_sx - pet_x_phys;
                            let raw_wy = anchor_sy - mid_y_phys;
                            if let Ok(cur) = win.outer_position() {
                                if (cur.x - raw_wx).abs() > 1 || (cur.y - raw_wy).abs() > 1 {
                                    win.set_outer_position(PhysicalPosition::new(raw_wx, raw_wy));
                                }
                            }
                            (raw_wx, raw_wy, anchor_sx, anchor_sy, sf)
                        } else {
                            (0, 0, rect.left, rect.top + self.side_peek_rel_y, 1.0)
                        };

                        if let Some([cx, cy]) = self.platform.cursor_pos() {
                            let body_sx = match side {
                                SideEdge::Left => pet_sx_now - (64.0 * sf_now).round() as i32,
                                SideEdge::Right => pet_sx_now + (64.0 * sf_now).round() as i32,
                            };
                            let cursor_on_outside = match side {
                                SideEdge::Left => cx <= pet_sx_now + (12.0 * sf_now) as i32,
                                SideEdge::Right => cx >= pet_sx_now - (12.0 * sf_now) as i32,
                            };
                            let dist = (((cx - body_sx) as f32).powi(2)
                                + ((cy - mid_sy_now) as f32).powi(2))
                            .sqrt();
                            let is_near = cursor_on_outside && dist <= 105.0 * sf_now;
                            if is_near && !self.side_peek_cursor_near {
                                self.side_peek_cursor_near = true;
                                if now.duration_since(self.last_side_peek_found_at)
                                    >= Duration::from_secs(12)
                                    && !self.agg.is_sleeping()
                                {
                                    self.last_side_peek_found_at = now;
                                    self.agg.expression = Expression::Surprised;
                                    self.puppet.trigger_bounce(-1.8);
                                    self.speak("SidePeekFound", false);
                                }
                            } else if !cursor_on_outside || dist > 135.0 * sf_now {
                                self.side_peek_cursor_near = false;
                            }
                        }

                        if !self.config.mute_bubbles
                            && !self.agg.is_sleeping()
                            && self.bubble.is_none()
                            && self.agg.activity == PetActivity::Idle
                            && now.duration_since(self.last_side_peek_idle_at)
                                >= Duration::from_secs(180)
                        {
                            if self.speak("SidePeekIdle", false) {
                                self.last_side_peek_idle_at = now;
                            }
                        }

                        let bounds = Self::side_peek_overlay_bounds(
                            pet_sx_now,
                            mid_sy_now,
                            side,
                            win_x,
                            win_y,
                            sf_now,
                            self.active_hud_rect(),
                        );
                        occluded_now = self.sync_perch_z_throttled(hwnd, bounds, now);
                    }
                } else {
                    self.side_peek_edge = None;
                    self.side_peek_cursor_near = false;
                    self.start_window_fall(now);
                }
            }
        } else if self.agg.is_perched() && !self.drag_active {
            if let Some(hwnd) = self.perched_hwnd {
                if let Some(rect) = self.platform.tracked_window_rect(hwnd) {
                    let sf_check = self
                        .window
                        .as_ref()
                        .map(|w| w.scale_factor() as f32)
                        .unwrap_or(1.0);
                    let wa = self.platform.monitor_work_area_for_point(
                        (rect.left + rect.right) / 2,
                        rect.top + 40,
                    );
                    if rect.top < wa.top + self.headroom_px(sf_check) + 6 {
                        self.start_window_fall(now);
                    } else {
                        if let Some(prev) = self.last_perch_rect {
                            let move_delta =
                                (rect.left - prev.left).abs() + (rect.top - prev.top).abs();
                            if move_delta > 22 && now >= self.shake_cooldown_until {
                                self.shake_energy += move_delta as f32;
                                if self.shake_energy > 95.0 {
                                    self.shake_energy = 0.0;
                                    self.shake_cooldown_until = now + Duration::from_secs(6);
                                    self.clear_stroll();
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
                                self.stroll_sprint = self.config.autonomous_idle_play
                                    && rand::thread_rng().gen_range(0..100) < 35;
                                if self.stroll_sprint {
                                    tgt = if self.stroll_dir > 0 { max_rel } else { min_rel };
                                }
                                self.stroll_target_x = Some(tgt as f32);
                                self.agg.activity = PetActivity::Strolling;
                            } else {
                                self.stroll_next_at = now + Duration::from_secs(36);
                            }
                        }

                        if self.bonk_recoil_remaining > 0.0 {
                            self.bonk_recoil_remaining = (self.bonk_recoil_remaining - dt).max(0.0);
                            let min_rel = 76.0;
                            let max_rel = (rect.width() - 76).max(76) as f32;
                            self.stroll_rel_x_f = (self.stroll_rel_x_f
                                + self.bonk_recoil_dir * 68.0 * dt)
                                .clamp(min_rel, max_rel);
                            self.perch_rel_x = self.stroll_rel_x_f.round() as i32;
                        } else if let Some(tgt) = self.stroll_target_x {
                            if self.agg.activity == PetActivity::Strolling {
                                let diff = tgt - self.stroll_rel_x_f;
                                let speed = if self.stroll_sprint { 185.0 } else { 28.0 };
                                let step = speed * dt;
                                if diff.abs() <= step.max(1.5) {
                                    let was_sprint = self.stroll_sprint;
                                    let dir = if diff.abs() > 0.1 {
                                        diff.signum()
                                    } else {
                                        self.stroll_dir as f32
                                    };
                                    self.stroll_rel_x_f = tgt;
                                    self.perch_rel_x = tgt.round() as i32;
                                    self.stroll_target_x = None;
                                    self.stroll_sprint = false;
                                    if was_sprint {
                                        self.stroll_dir = -self.stroll_dir;
                                        self.stroll_next_at = now + Duration::from_secs(48);
                                        self.trigger_run_wall_bonk(dir);
                                    } else {
                                        self.agg.activity = PetActivity::Idle;
                                        self.stroll_next_at = now + Duration::from_secs(44);
                                    }
                                } else {
                                    self.stroll_rel_x_f += diff.signum() * step;
                                    self.perch_rel_x = self.stroll_rel_x_f.round() as i32;
                                }
                            } else {
                                self.stroll_target_x = None;
                                self.stroll_sprint = false;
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
                                    win.set_outer_position(PhysicalPosition::new(
                                        target_wx, target_wy,
                                    ));
                                }
                            }
                            (target_wx, target_wy, target_wx + pet_x_phys, sf)
                        } else {
                            (0, 0, rect.left + self.perch_rel_x, 1.0)
                        };
                        let bounds = Self::overlay_bounds_with_hud(
                            pet_sx_now,
                            win_y + (PET_SEAT_Y * sf_now).round() as i32,
                            win_x,
                            win_y,
                            sf_now,
                            self.active_hud_rect(),
                        );
                        occluded_now = self.sync_perch_z_throttled(hwnd, bounds, now);
                    }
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
        let hud_mode = self.config.resolved_hud_mode();
        if hud_mode != HudDisplayMode::Hidden || self.hud_alpha > 0.01 || self.hud_tinker.is_some() {
            self.ui_raster.prepare_hud_with_privacy(
                &self.latest_metrics,
                &self.last_quota,
                self.hud_expanded,
                self.config.privacy_mode,
            );
        }
        let primary_quota = self
            .last_quota
            .resolve_primary(&self.latest_metrics.model_family);
        let has_quota = self.last_quota.available && primary_quota.is_some();
        let (hud_w, hud_h) = self
            .ui_raster
            .cached_hud()
            .map(|pm| (pm.logical_w, pm.logical_h))
            .unwrap_or((HUD_W, 82.0));

        // Multi-monitor layout calculation using pet anchor's active monitor
        let (win_px_x, win_px_y, pet_sx, seat_sy, sf) = if let Some(win) = &self.window {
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
        let side_peek_outside = self.side_peek_outside();
        let hud_visible = self.hud_alpha > 0.25 && self.ui_raster.cached_hud().is_some();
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
                            IdlePlaySpotKind::WindowSide(_, _) => MotionStyle::None,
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
                    self.latest_metrics.has_data,
                    has_quota,
                    None,
                    [0.0, 0.0],
                    side_peek_outside,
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

        let now_local = Local::now();
        let is_late_night = now_local.hour() >= 23 || now_local.hour() < 5;
        let is_talking = self.bubble.as_ref().is_some_and(|b| b.is_typing());
        let farewell_progress = self
            .leaving_started_at
            .map(|t| (now.duration_since(t).as_secs_f32() / 1.35).clamp(0.0, 1.0));
        let active_expr = match motion_style {
            MotionStyle::PushHud { .. } | MotionStyle::PullHud { .. } => Expression::Pout,
            _ if self.agg.activity == PetActivity::Idle && self.agg.is_sulking => Expression::Pout,
            _ if self.agg.activity == PetActivity::Idle
                && (self.agg.quota_mood == "empty" || is_late_night)
                && matches!(self.agg.expression, Expression::Smile | Expression::Calm) =>
            {
                Expression::Drowsy
            }
            _ => self.agg.expression,
        };
        let outfit_changed = self.sync_active_outfit();
        if outfit_changed && !self.puppet.is_mesh() {
            self.puppet.trigger_bounce(-1.2);
        }
        let winter_active = self.agg.active_outfit == "winter";
        let mut mesh_sync: Option<(Vec<_>, Vec<_>)> = None;
        if self.puppet.is_mesh() {
            let mesh_input = MeshBehaviorInput {
                tool_category: self.agg.tool_category.clone(),
                active_sessions: self.agg.active_sessions,
                subagent_count: self.agg.subagent_count,
                quota_mood: self.agg.quota_mood.clone(),
                reset_soon: self.agg.quota_reset_soon,
                is_sulking: self.agg.is_sulking,
                is_late_night,
                is_talking,
                outfit_winter: winter_active,
                time_slot: time_slot_for(now_local.hour()).into(),
                festival: festival_for(now_local.date_naive()).unwrap_or("").into(),
                side_peek_cursor_near: self.side_peek_cursor_near,
                farewell_progress,
            };
            let (uploads, evictions) = self.puppet.update_mesh(
                raw_dt,
                self.agg.posture,
                self.agg.activity,
                cursor_rel,
                self.drag_vx,
                &mesh_input,
                &mut self.assets,
                self.config.pet_scale,
            );
            if !uploads.is_empty() || !evictions.is_empty() {
                mesh_sync = Some((uploads, evictions));
            }
        } else {
            self.puppet.set_cutout_mood(CutoutMoodInput {
                tool_category: self.agg.tool_category.clone(),
                quota_mood: self.agg.quota_mood.clone(),
                is_sulking: self.agg.is_sulking,
                is_late_night,
                is_talking,
                subagent_count: self.agg.subagent_count,
                side_peek_cursor_near: self.side_peek_cursor_near,
                farewell_progress,
                active_outfit: self.agg.active_outfit.clone(),
            });
            self.puppet.update(
                raw_dt,
                self.agg.posture,
                self.agg.activity,
                active_expr,
                motion_style,
                cursor_rel,
                self.drag_vx,
                &self.assets,
                self.config.pet_scale,
            );
        }
        self.drag_vx *= (-raw_dt * 12.0).exp();

        let mut layout = compute_ui_layout(
            pet_sx,
            mon.left,
            mon.right,
            sf,
            hud_w,
            hud_h,
            self.latest_metrics.has_data,
            has_quota,
            None,
            hud_offset,
            side_peek_outside,
        );

        let hud_pos_active = (self.hud_alpha > 0.01
            || hud_mode == HudDisplayMode::Always
            || self.hud_tinker.is_some())
            && self.ui_raster.cached_hud().is_some();
        if hud_pos_active {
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
            layout.reposition_hud(vx, vy, self.latest_metrics.has_data, has_quota);
        } else {
            self.hud_visual_pos = None;
            self.hud_animating = false;
        }
        self.last_layout = layout;

        let perch_hint_rect = if self.drag_active && self.drag_moved {
            if let Some((target, locked)) = self.drag_perch_preview {
                self.ui_raster.prepare_perch_hint_labeled(locked, false);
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
            } else if let Some((st, locked)) = self.drag_side_preview {
                self.ui_raster.prepare_perch_hint_labeled(locked, true);
                self.ui_raster.cached_perch_hint().map(|pm| {
                    let edge_x = match st.side {
                        SideEdge::Left => (st.rect.left - win_px_x) as f32 / sf.max(0.5),
                        SideEdge::Right => (st.rect.right - win_px_x) as f32 / sf.max(0.5),
                    };
                    let hx = (edge_x - pm.logical_w * 0.5)
                        .clamp(6.0, WINDOW_W as f32 - 6.0 - pm.logical_w);
                    let hy = (PET_SEAT_Y - 86.0 - pm.logical_h * 0.5)
                        .clamp(8.0, WINDOW_H as f32 - pm.logical_h - 4.0);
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

        if let Some(msg) = self.pending_config_error.take() {
            self.show_custom_bubble_policy(msg, 5, BubblePolicy::BypassMute);
        }

        let bubble_rect = if let Some(b) = &self.bubble {
            self.ui_raster
                .prepare_bubble_typed(&b.full_text, b.visible_slice(), layout.side);
            self.ui_raster.cached_bubble().map(|pm| {
                compute_bubble_rect(
                    pet_sx,
                    mon.left,
                    mon.right,
                    sf,
                    layout.side,
                    pm.logical_w,
                    pm.logical_h,
                    side_peek_outside.is_some(),
                )
            })
        } else {
            None
        };
        self.last_bubble_rect = bubble_rect;

        let _ = self.poll_cursor_interaction(now);

        let hud_target = self.hud_target_alpha();
        let hud_diff = hud_target - self.hud_alpha;
        if hud_diff.abs() < 0.01 {
            self.hud_alpha = hud_target;
        } else {
            self.hud_alpha = (self.hud_alpha + hud_diff.signum() * (raw_dt * 7.5).min(hud_diff.abs()))
                .clamp(0.0, 1.0);
        }

        if self.menu_open {
            self.ui_raster.prepare_menu(
                self.hovered_action,
                !self.config.autonomous_idle_play,
                hud_mode,
                self.agg.is_sleeping(),
            );
        }

        let bubble_state = self.bubble.as_ref().and_then(|b| {
            let alpha = b.alpha(now);
            let rect = bubble_rect?;
            let pm = self.ui_raster.cached_bubble()?;
            Some((rect, pm, alpha))
        });

        let show_hud = self.hud_alpha > 0.01 && self.ui_raster.cached_hud().is_some();
        let perch_hint = perch_hint_rect.and_then(|r| {
            self.ui_raster
                .cached_perch_hint()
                .map(|pm| (r, pm, 1.0f32))
        });

        let pet_opacity = if self.click_through_active() {
            0.42
        } else {
            1.0
        };
        if let Some(renderer) = &mut self.renderer {
            if let Some((uploads, evictions)) = mesh_sync {
                renderer.sync_mesh_textures(&uploads, &evictions);
            }
            let draw_meshes = self.puppet.draw_meshes();
            let draw_quads = if draw_meshes.is_empty() {
                self.puppet.draw_quads()
            } else {
                &[]
            };
            renderer.render(FrameOverlayState {
                quads: draw_quads,
                meshes: draw_meshes,
                particles: &self.puppet.particles,
                layout,
                show_hud,
                hud_alpha: self.hud_alpha,
                has_ctx: self.latest_metrics.has_data,
                ctx_known: self.latest_metrics.ctx_known,
                ctx_pct: self.agg.ctx_pct,
                cache_hit_pct: self.agg.cache_hit_pct,
                has_quota,
                quota_pct: primary_quota.map(|p| p.pct),
                pet_opacity,
                theme: *self.ui_raster.theme(),
                bubble: bubble_state,
                menu: self.menu_open.then(|| self.ui_raster.cached_menu()).flatten(),
                hud: show_hud.then(|| self.ui_raster.cached_hud()).flatten(),
                perch_hint,
            });
        }
    }
}

impl Drop for DaemonApp {
    fn drop(&mut self) {
        let _ = self.telemetry_tx.send(TelemetryCmd::Shutdown);
        if let Some(h) = self.telemetry_thread.take() {
            let _ = h.join();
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

        renderer.upload_character_pack_in_place(&mut self.assets.textures);
        self.assets.release_cpu_rgba();

        self.window = Some(window);
        self.renderer = Some(renderer);
        self.agg.active_outfit.clear();
        self.sync_active_outfit();
        self.snap_to_corner(true);
        self.trigger_greeting_pose();
        self.speak("SessionStart", true);
        if let Some(warn) = self.startup_warning.take() {
            self.show_custom_bubble_policy(warn, 6, BubblePolicy::BypassMute);
        }

        let proxy = self.proxy.clone();
        self.quota.maybe_refresh(true, move |q| {
            let _ = proxy.send_event(AppEvent::QuotaUpdated(q));
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Hook(payload) => self.handle_hook(payload),
            AppEvent::TelemetryUpdated(upd) => self.apply_telemetry_update(upd),
            AppEvent::TelemetryMetricsOnly {
                active_path,
                metrics,
            } => {
                let prev_family = self.latest_metrics.model_family.clone();
                let prev_phase = self.agg.run_phase;
                let switched = active_path.as_deref().map(normalize_session_path)
                    != self.watched_transcript_path.as_deref().map(normalize_session_path);
                if switched {
                    self.bubble_queue.clear();
                    let key = active_path
                        .as_ref()
                        .map(|p| canonical_session_key_from_path(p))
                        .unwrap_or_default();
                    if key.is_empty() {
                        self.agg.clear_disconnected_session();
                        self.last_announced_session_title.clear();
                    } else {
                        self.agg.switch_session(&key);
                    }
                    self.watched_transcript_path = active_path;
                }
                self.latest_metrics = metrics;
                self.agg.update_metrics(&self.latest_metrics);
                if !switched
                    && Instant::now().duration_since(self.last_stop_hook_at) < Duration::from_secs(4)
                    && matches!(prev_phase, RunPhase::Error | RunPhase::Canceled)
                {
                    self.agg.run_phase = prev_phase;
                }
                if self.agg.run_phase == RunPhase::Running
                    && self.agg.activity == PetActivity::Idle
                    && self.agg.posture != PetPosture::Dragged
                {
                    self.agg.mark_live_agy_state(true, false, false);
                }
                self.sync_quota_for_model_family(&prev_family);
            }
            AppEvent::QuotaUpdated(q) => {
                self.quota.mark_finished();
                if q.available || !self.last_quota.available {
                    let prev_primary = self
                        .last_quota
                        .resolve_primary(&self.latest_metrics.model_family);
                    let next_primary = q.resolve_primary(&self.latest_metrics.model_family);
                    let refreshed_5h = match (prev_primary, next_primary) {
                        (Some(prev), Some(curr))
                            if prev.window_label == curr.window_label
                                && prev.is_third_party == curr.is_third_party =>
                        {
                            ((curr.pct - prev.pct) >= 0.15 && curr.pct >= 0.90)
                                || (prev.pct <= 0.60 && curr.pct >= prev.pct + 0.25)
                        }
                        _ => false,
                    };
                    self.last_quota = q.clone();
                    self.agg.update_quota(&q);
                    if refreshed_5h {
                        self.last_quota_tier = "ok".into();
                        self.last_reset_soon_announced_at = None;
                        let can_animate = !self.agg.is_sleeping()
                            && self.agg.posture != PetPosture::Dragged
                            && self.window_fall.is_none()
                            && self.agg.activity != PetActivity::Working;
                        if can_animate {
                            self.puppet.trigger_mesh_override("gift", 4.2, Some("bounce"));
                        }
                        let started_tinker = self.config.resolved_hud_mode() != HudDisplayMode::Hidden
                            && self.start_hud_tinker(true, Some("QuotaRefreshed"));
                        if !started_tinker && !self.agg.is_sleeping() {
                            if can_animate {
                                self.puppet.trigger_soft_bounce(-1.8);
                            }
                            self.speak("QuotaRefreshed", false);
                        }
                    } else if q.available {
                        let tier = self.agg.quota_mood.clone();
                        let mut tier_announced = false;
                        if tier != self.last_quota_tier && self.last_quota_tier != "unknown" {
                            let can_animate_tier = !self.agg.is_sleeping()
                                && self.agg.posture != PetPosture::Dragged
                                && self.window_fall.is_none()
                                && self.agg.activity != PetActivity::Working;
                            match tier.as_str() {
                                "empty" => {
                                    if can_animate_tier {
                                        self.puppet
                                            .trigger_mesh_override("exhausted", 4.2, Some("flop"));
                                    }
                                    self.speak("QuotaEmpty", true);
                                    tier_announced = true;
                                }
                                "critical" => {
                                    if can_animate_tier {
                                        self.puppet
                                            .trigger_mesh_override("tired", 3.4, Some("flop"));
                                    }
                                    self.speak("QuotaCritical", true);
                                    tier_announced = true;
                                }
                                "low" => {
                                    if can_animate_tier {
                                        self.puppet
                                            .trigger_mesh_override("tired", 2.8, Some("flop"));
                                    }
                                    self.speak("QuotaLow", false);
                                    tier_announced = true;
                                }
                                _ => {}
                            }
                        }
                        self.last_quota_tier = tier;
                        self.maybe_announce_quota_reset_soon(tier_announced);
                    }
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
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => self.begin_farewell(),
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
                        self.pressed_menu_action = None;
                        if let Some([lx, ly]) = local {
                            if self.menu_open && self.last_layout.menu_rect.contains(lx, ly) {
                                self.pressed_menu_action = OverlayUiRasterizer::menu_hit_test(
                                    self.last_layout.menu_rect,
                                    lx,
                                    ly,
                                );
                                return;
                            }
                            if self.last_bubble_rect.map(|r| r.contains(lx, ly)).unwrap_or(false) {
                                if let Some(b) = &mut self.bubble {
                                    if b.is_typing() {
                                        b.finish_typing(Instant::now());
                                    } else {
                                        self.bubble = None;
                                    }
                                }
                                return;
                            }
                            if self.hud_alpha > 0.25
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
                                        self.drag_last_sample_at = Some(Instant::now());
                                        self.drag_start_win = [wp.x, wp.y];
                                    }
                                }
                            }
                        }
                    }
                    ElementState::Released => {
                        if let Some(pressed_act) = self.pressed_menu_action.take() {
                            self.drag_active = false;
                            self.drag_last_sample_at = None;
                            if self.menu_open {
                                if let Some([lx, ly]) = local {
                                    if OverlayUiRasterizer::menu_hit_test(
                                        self.last_layout.menu_rect,
                                        lx,
                                        ly,
                                    ) == Some(pressed_act)
                                    {
                                        self.handle_quick_action(pressed_act);
                                    }
                                }
                            }
                            return;
                        }
                        if self.drag_active {
                            self.drag_active = false;
                            self.drag_last_sample_at = None;
                            let preview = self.drag_perch_preview.take();
                            let side_preview = self.drag_side_preview.take();
                            let clicked_zone = self.pressed_zone;
                            self.pressed_zone = PetHitZone::None;
                            if !self.drag_moved {
                                let now = Instant::now();
                                let cur_xy = local.unwrap_or([PET_ANCHOR_X, PET_SEAT_Y - 80.0]);
                                let is_double = clicked_zone != PetHitZone::Tail
                                    && self.last_pet_click.as_ref().is_some_and(|prev| {
                                        prev.zone == clicked_zone
                                            && now.duration_since(prev.at)
                                                <= Duration::from_millis(320)
                                            && (cur_xy[0] - prev.xy[0])
                                                .hypot(cur_xy[1] - prev.xy[1])
                                                <= 12.0
                                    });
                                if self.agg.is_sleeping() {
                                    self.last_pet_click = None;
                                    self.handle_quick_action(QuickAction::ToggleSleep);
                                } else if self.menu_open {
                                    self.last_pet_click = None;
                                    self.menu_open = false;
                                } else if is_double {
                                    // Double-click: cleanly undo single-click side effects without re-entering sulk or clobbering Working.
                                    if let Some(prev) = self.last_pet_click.take() {
                                        if !prev.was_coax {
                                            self.agg.poke_anger = prev.pre_anger;
                                            self.agg.is_sulking = prev.pre_sulk;
                                            self.agg.last_poke = prev.pre_last_poke;
                                        }
                                        if prev.zone == PetHitZone::Head {
                                            self.agg.headpat_combo = prev.pre_headpat_combo;
                                            self.agg.last_headpat = prev.pre_last_headpat;
                                        }
                                        self.cancel_idle_play(now);
                                        if prev.zone == PetHitZone::Body {
                                            self.puppet.clear_poke_shudder();
                                        }
                                        let was_working =
                                            self.agg.activity == PetActivity::Working;
                                        if prev.pre_activity == PetActivity::Working
                                            && !was_working
                                            && self.agg.run_phase == RunPhase::Running
                                        {
                                            self.agg.activity = PetActivity::Working;
                                            self.agg.expression = prev.pre_expression;
                                            self.agg.activity_until = prev.pre_activity_until;
                                        } else if self.agg.run_phase == RunPhase::Running {
                                            self.agg.activity = PetActivity::Working;
                                            if !self.agg.expression.is_working_steady() {
                                                self.agg.expression = if self.agg.error_streak > 0
                                                    || self.agg.ctx_pct >= 0.72
                                                {
                                                    Expression::Jitome
                                                } else {
                                                    Expression::Serious
                                                };
                                            }
                                        } else {
                                            self.agg.activity = PetActivity::Happy;
                                            self.agg.expression = Expression::Starry;
                                            self.agg.activity_until =
                                                Some(now + Duration::from_secs(3));
                                        }
                                    }
                                    if self.agg.activity != PetActivity::Working {
                                        self.puppet.trigger_mesh_override("gift", 1.8, Some("hop"));
                                    }
                                    self.puppet.trigger_bounce(-2.2);
                                    self.puppet.trigger_perch_sparkle();
                                    self.speak("UserClick", true);
                                } else {
                                    let pre_anger = self.agg.poke_anger;
                                    let pre_sulk = self.agg.is_sulking;
                                    let pre_activity = self.agg.activity;
                                    let pre_expression = self.agg.expression;
                                    let pre_activity_until = self.agg.activity_until;
                                    let pre_headpat_combo = self.agg.headpat_combo;
                                    let pre_last_headpat = self.agg.last_headpat;
                                    let pre_last_poke = self.agg.last_poke;
                                    let mut was_coax = false;
                                    match clicked_zone {
                                        PetHitZone::Head => {
                                            self.cancel_idle_play(now);
                                            let ev = self.agg.record_headpat();
                                            if ev == "PokeCoax" {
                                                was_coax = true;
                                                self.puppet.trigger_mesh_override(
                                                    "coaxed",
                                                    3.2,
                                                    Some("nod"),
                                                );
                                                self.puppet.trigger_cutout_poke("PokeCoax");
                                            }
                                            self.puppet.trigger_headpat();
                                            self.speak(&ev, true);
                                        }
                                        PetHitZone::Tail => {
                                            self.cancel_idle_play(now);
                                            let ev = self.agg.record_tail_poke();
                                            self.puppet.trigger_tail_poke();
                                            self.speak(&ev, true);
                                        }
                                        _ => {
                                            self.cancel_idle_play(now);
                                            if matches!(
                                                self.agg.run_phase,
                                                RunPhase::Running | RunPhase::WaitingInput
                                            ) {
                                                let lang = self.config.resolved_lang();
                                                let kind_for_msg = if self.config.privacy_mode {
                                                    i18n::sanitize_live_status_kind(
                                                        &self.agg.live_status_kind,
                                                    )
                                                } else {
                                                    self.agg.live_status_kind.clone()
                                                };
                                                let status =
                                                    i18n::format_live_status(&kind_for_msg, lang);
                                                let msg = if !status.is_empty() {
                                                    status
                                                } else if self.agg.step_total > 0
                                                    && self.config.privacy_mode
                                                {
                                                    format!(
                                                        "{}/{}",
                                                        self.agg.step_done, self.agg.step_total
                                                    )
                                                } else if !self.agg.active_step.is_empty()
                                                    && self.agg.step_total > 0
                                                {
                                                    format!(
                                                        "{} ({}/{})",
                                                        self.agg.active_step,
                                                        self.agg.step_done,
                                                        self.agg.step_total
                                                    )
                                                } else if self.agg.run_phase
                                                    == RunPhase::WaitingInput
                                                {
                                                    i18n::format_live_status(
                                                        &LiveStatusKind::WaitingInput,
                                                        lang,
                                                    )
                                                } else {
                                                    i18n::format_live_status(
                                                        &LiveStatusKind::Thinking,
                                                        lang,
                                                    )
                                                };
                                                self.puppet.trigger_soft_bounce(-1.2);
                                                self.show_custom_bubble_policy(
                                                    msg,
                                                    4,
                                                    BubblePolicy::BypassMute,
                                                );
                                            } else {
                                                self.trigger_poke_feedback();
                                            }
                                        }
                                    }
                                    self.last_pet_click = Some(LastPetClick {
                                        at: now,
                                        zone: clicked_zone,
                                        xy: cur_xy,
                                        pre_anger,
                                        pre_sulk,
                                        pre_activity,
                                        pre_expression,
                                        pre_activity_until,
                                        pre_headpat_combo,
                                        pre_last_headpat,
                                        pre_last_poke,
                                        was_coax,
                                    });
                                }
                            } else {
                                // Drop: check window top-edge perch (prefer preview target if still valid)
                                let mut snapped = false;
                                if self.config.enable_window_perch {
                                    if let Some(win) = self.window.as_ref().map(Arc::clone) {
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
                                                            .and_then(|rect| {
                                                                let wa = self
                                                                    .platform
                                                                    .monitor_work_area_for_point(
                                                                        (rect.left + rect.right) / 2,
                                                                        rect.top + 40,
                                                                    );
                                                                (rect.top
                                                                    >= wa.top + headroom + 6)
                                                                    .then_some(PerchTarget {
                                                                        hwnd_raw: t.hwnd_raw,
                                                                        rect,
                                                                    })
                                                            })
                                                    })
                                                });
                                            if let Some(target) = found {
                                                self.perched_hwnd = Some(target.hwnd_raw);
                                                self.last_perch_rect = Some(target.rect);
                                                self.side_peek_edge = None;
                                                self.side_peek_cursor_near = false;
                                                self.perch_rel_x = (pet_sx - target.rect.left)
                                                    .clamp(48, (target.rect.width() - 48).max(48));
                                                self.perch_anchor_x = self.perch_rel_x;
                                                self.stroll_rel_x_f = self.perch_rel_x as f32;
                                                self.clear_stroll();
                                                self.agg.posture = PetPosture::PerchedWindow;
                                                if self.agg.run_phase == RunPhase::Running {
                                                    self.agg.activity = PetActivity::Working;
                                                    self.agg.expression = Expression::Serious;
                                                } else {
                                                    self.agg.activity = PetActivity::Idle;
                                                    self.agg.expression = Expression::Smile;
                                                }
                                                self.agg.last_activity = Instant::now();
                                                let raw_y = target.rect.top
                                                    - (PET_SEAT_Y * sf).round() as i32;
                                                let (cx, cy) = self.clamp_window_pos(wp.x, raw_y, sf);
                                                win.set_outer_position(PhysicalPosition::new(cx, cy));
                                                let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                                                let bounds = Self::overlay_bounds_with_hud(
                                                    cx + pet_x_phys,
                                                    cy + (PET_SEAT_Y * sf).round() as i32,
                                                    cx,
                                                    cy,
                                                    sf,
                                                    self.active_hud_rect(),
                                                );
                                                let _ = self.sync_perch_z_throttled(
                                                    target.hwnd_raw,
                                                    bounds,
                                                    Instant::now(),
                                                );
                                                self.puppet.trigger_bounce(-2.5);
                                                self.puppet.trigger_perch_sparkle();
                                                self.speak("PerchLand", true);
                                                snapped = true;
                                            }
                                        }
                                    }
                                }
                                if !snapped
                                    && self.config.enable_window_perch
                                    && self.assets.supports_side_peek()
                                {
                                    if let Some(win) = self.window.as_ref().map(Arc::clone) {
                                        if let Ok(wp) = win.outer_position() {
                                            let sf = win.scale_factor() as f32;
                                            let pet_sx = wp.x + (PET_ANCHOR_X * sf).round() as i32;
                                            let mid_sy = wp.y + ((PET_SEAT_Y - 86.0) * sf).round() as i32;
                                            let min_margin = self.min_side_margin_px(sf);
                                            let found_side = self
                                                .platform
                                                .find_side_perch_candidate(
                                                    pet_sx,
                                                    mid_sy,
                                                    self.self_hwnd,
                                                    min_margin,
                                                )
                                                .or_else(|| {
                                                    side_preview.and_then(|(st, _)| {
                                                        self.platform
                                                            .tracked_window_rect(st.hwnd_raw)
                                                            .and_then(|rect| {
                                                                let wa = self
                                                                    .platform
                                                                    .monitor_work_area_for_point(
                                                                        (rect.left + rect.right) / 2,
                                                                        mid_sy,
                                                                    );
                                                                let ok = match st.side {
                                                                    SideEdge::Left => {
                                                                        rect.left - wa.left
                                                                            >= min_margin
                                                                    }
                                                                    SideEdge::Right => {
                                                                        wa.right - rect.right
                                                                            >= min_margin
                                                                    }
                                                                };
                                                                ok.then_some(SidePerchTarget {
                                                                    hwnd_raw: st.hwnd_raw,
                                                                    rect,
                                                                    side: st.side,
                                                                })
                                                            })
                                                    })
                                                });
                                            if let Some(st) = found_side {
                                                self.perched_hwnd = Some(st.hwnd_raw);
                                                self.last_perch_rect = Some(st.rect);
                                                self.side_peek_edge = Some(st.side);
                                                self.clear_stroll();
                                                let (anchor_sy, rel_y) =
                                                    self.clamp_side_peek_anchor_y(
                                                        st.rect, mid_sy, sf,
                                                    );
                                                self.side_peek_rel_y = rel_y;
                                                self.side_peek_cursor_near = false;
                                                self.agg.posture = match st.side {
                                                    SideEdge::Left => PetPosture::SidePeekLeft,
                                                    SideEdge::Right => PetPosture::SidePeekRight,
                                                };
                                                if self.agg.run_phase == RunPhase::Running {
                                                    self.agg.activity = PetActivity::Working;
                                                    self.agg.expression = Expression::Serious;
                                                } else {
                                                    self.agg.activity = PetActivity::Idle;
                                                    self.agg.expression = Expression::Shy;
                                                }
                                                self.agg.last_activity = Instant::now();
                                                let anchor_sx = match st.side {
                                                    SideEdge::Left => st.rect.left,
                                                    SideEdge::Right => st.rect.right,
                                                };
                                                let raw_x = anchor_sx - (PET_ANCHOR_X * sf).round() as i32;
                                                let raw_y = anchor_sy
                                                    - ((PET_SEAT_Y - 86.0) * sf).round() as i32;
                                                win.set_outer_position(PhysicalPosition::new(raw_x, raw_y));
                                                let bounds = Self::side_peek_overlay_bounds(
                                                    anchor_sx,
                                                    anchor_sy,
                                                    st.side,
                                                    raw_x,
                                                    raw_y,
                                                    sf,
                                                    self.active_hud_rect(),
                                                );
                                                let _ = self.sync_perch_z_throttled(
                                                    st.hwnd_raw,
                                                    bounds,
                                                    Instant::now(),
                                                );
                                                self.puppet.trigger_bounce(-1.8);
                                                self.puppet.trigger_perch_sparkle();
                                                self.speak("SidePeekAttach", true);
                                                snapped = true;
                                            }
                                        }
                                    }
                                }
                                if !snapped {
                                    self.perched_hwnd = None;
                                    self.last_perch_rect = None;
                                    self.side_peek_edge = None;
                                    self.side_peek_cursor_near = false;
                                    self.clear_stroll();
                                    self.agg.posture = PetPosture::Grounded;
                                    if self.agg.run_phase == RunPhase::Running {
                                        self.agg.activity = PetActivity::Working;
                                        self.agg.expression = Expression::Serious;
                                    } else {
                                        self.agg.activity = PetActivity::Idle;
                                        self.agg.expression = Expression::Smile;
                                    }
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
                let now = Instant::now();
                self.pressed_menu_action = None;
                self.menu_open = !self.menu_open;
                if self.menu_open {
                    self.cancel_idle_play(now);
                    self.agg.last_activity = now;
                    self.puppet.trigger_bounce(-1.1);
                }
            }
            WindowEvent::CursorMoved { .. } => {
                if self.drag_active {
                    if let Some(c) = self.platform.cursor_pos() {
                        let sf = self
                            .window
                            .as_ref()
                            .map(|w| w.scale_factor() as f32)
                            .unwrap_or(1.0);
                        let drag_thresh = (5.0 * sf).round() as i32;
                        let dx = c[0] - self.drag_start_cursor[0];
                        let dy = c[1] - self.drag_start_cursor[1];
                        if dx.abs() > drag_thresh || dy.abs() > drag_thresh {
                            self.drag_moved = true;
                            self.last_pet_click = None;
                            self.menu_open = false;
                            self.cancel_idle_play(Instant::now());
                            self.perched_hwnd = None;
                            self.last_perch_rect = None;
                            self.side_peek_edge = None;
                            self.side_peek_cursor_near = false;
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
                            let sample_now = Instant::now();
                            let dt_drag = self
                                .drag_last_sample_at
                                .map(|t| sample_now.duration_since(t).as_secs_f32())
                                .unwrap_or(0.016)
                                .clamp(0.004, 0.1);
                            self.drag_last_sample_at = Some(sample_now);
                            let step_dx = (c[0] - self.drag_last_cursor_x) as f32;
                            self.drag_last_cursor_x = c[0];
                            let raw_vx = ((step_dx / sf.max(0.5)) / dt_drag).clamp(-2400.0, 2400.0);
                            self.drag_vx = self.drag_vx * 0.4 + raw_vx * 0.6;
                            self.puppet.trigger_drag_velocity(self.drag_vx);

                            // Detect vigorous back-and-forth shaking while dragging -> dizzy reaction
                            if sample_now.duration_since(self.drag_shake_window_start)
                                > Duration::from_millis(1200)
                            {
                                self.drag_reversals = 0;
                                self.drag_last_dir = 0;
                                self.drag_shake_window_start = sample_now;
                            }
                            if step_dx.abs() >= 18.0 * sf {
                                let nd = if step_dx > 0.0 { 1 } else { -1 };
                                if self.drag_last_dir != 0 && nd != self.drag_last_dir {
                                    self.drag_reversals += 1;
                                }
                                self.drag_last_dir = nd;
                                if self.drag_reversals >= 4 {
                                    self.drag_reversals = 0;
                                    self.drag_shake_window_start = sample_now;
                                    let ev = self.agg.record_shaken();
                                    self.puppet.trigger_mesh_override("dizzy", 3.2, Some("shake"));
                                    self.puppet.trigger_cutout_shaken();
                                    self.speak(ev, true);
                                }
                            }

                            let mut final_wx = self.drag_start_win[0] + dx;
                            let mut final_wy = self.drag_start_win[1] + dy;
                            let mut new_preview: Option<(PerchTarget, bool)> = None;
                            let mut new_side_preview: Option<(SidePerchTarget, bool)> = None;
                            if self.config.enable_window_perch {
                                let pet_x_phys = (PET_ANCHOR_X * sf).round() as i32;
                                let seat_y_phys = (PET_SEAT_Y * sf).round() as i32;
                                let mid_y_phys = ((PET_SEAT_Y - 86.0) * sf).round() as i32;
                                let raw_pet_sx = final_wx + pet_x_phys;
                                let raw_seat_sy = final_wy + seat_y_phys;
                                let raw_mid_sy = final_wy + mid_y_phys;
                                let headroom = Self::headroom_for(self.config.pet_scale, sf);
                                let min_side_margin = self.min_side_margin_px(sf);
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
                                } else if self.assets.supports_side_peek() {
                                    if let Some(st) = self.platform.find_side_perch_candidate(
                                        raw_pet_sx,
                                        raw_mid_sy,
                                        self.self_hwnd,
                                        min_side_margin,
                                    ) {
                                        let edge_x = match st.side {
                                            SideEdge::Left => st.rect.left,
                                            SideEdge::Right => st.rect.right,
                                        };
                                        let dx_err = edge_x - raw_pet_sx;
                                        let locked = dx_err.abs() <= 28;
                                        final_wx = if locked {
                                            edge_x - pet_x_phys
                                        } else {
                                            final_wx + (dx_err as f32 * 0.38).round() as i32
                                        };
                                        new_side_preview = Some((st, locked));
                                    }
                                }
                            }
                            let prev_locked = self
                                .drag_perch_preview
                                .map(|(_, l)| l)
                                .or_else(|| self.drag_side_preview.map(|(_, l)| l));
                            let now_locked = new_preview
                                .map(|(_, l)| l)
                                .or_else(|| new_side_preview.map(|(_, l)| l));
                            if (new_preview.is_some() || new_side_preview.is_some())
                                && (prev_locked.is_none() || (prev_locked == Some(false) && now_locked == Some(true)))
                            {
                                self.puppet.trigger_perch_sparkle();
                                self.puppet.trigger_bounce(-0.85);
                            }
                            self.drag_perch_preview = new_preview;
                            self.drag_side_preview = new_side_preview;
                            self.agg.expression = match now_locked {
                                Some(true) => Expression::WinkLaugh,
                                Some(false) => Expression::Smile,
                                None => Expression::Pout,
                            };

                            if let Some(w) = &self.window {
                                w.set_outer_position(PhysicalPosition::new(final_wx, final_wy));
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
            WindowEvent::Focused(false) => {
                self.pressed_menu_action = None;
                self.cancel_active_drag();
            }
            WindowEvent::CursorLeft { .. } => {
                self.pressed_menu_action = None;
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
        let now = Instant::now();
        let exit_at = self
            .leaving_started_at
            .map(|started| started + Duration::from_millis(1350));
        if let Some(deadline) = exit_at {
            if !self.visible || now >= deadline {
                event_loop.exit();
                return;
            }
        }
        if !self.visible {
            self.redraw_scheduled = false;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        let poll_input = !self.fully_occluded && !self.click_through_active();
        if poll_input && now >= self.next_input_poll_at {
            self.next_input_poll_at = now + Duration::from_millis(30);
            if self.poll_cursor_interaction(now) {
                self.bump_redraw_now();
            }
        }
        let interval = self.target_frame_interval(now);
        if self.redraw_scheduled && now < self.next_frame_at {
            let mut wake_at = self.next_frame_at;
            if poll_input {
                wake_at = wake_at.min(self.next_input_poll_at);
            }
            if let Some(deadline) = exit_at {
                wake_at = wake_at.min(deadline);
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(wake_at));
            return;
        }
        if now >= self.next_frame_at {
            self.next_frame_at = now + interval;
            self.redraw_scheduled = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        } else {
            let capped = now + interval;
            if capped < self.next_frame_at {
                self.next_frame_at = capped;
            }
        }
        let mut wake_at = self.next_frame_at;
        if poll_input {
            wake_at = wake_at.min(self.next_input_poll_at);
        }
        if let Some(deadline) = exit_at {
            wake_at = wake_at.min(deadline);
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake_at));
    }
}
