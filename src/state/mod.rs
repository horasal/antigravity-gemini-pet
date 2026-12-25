use crate::hook::{HookEventKind, HookPayload};
use crate::i18n::Lang;
use crate::telemetry::quota::{QuotaStatus, format_countdown_from};
use crate::telemetry::transcript::{LiveStatusKind, RunPhase, TranscriptMetrics};
use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike, Utc};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    Success,
    Continuing,
    Canceled,
    Error,
}

#[derive(Debug, Clone)]
struct ConversationContext {
    lang_stack: String,
    error_streak: u32,
    recent_error: String,
    last_tool: String,
    last_command: String,
    touched_files: VecDeque<String>,
    project_name: String,
    active_step: String,
    step_done: usize,
    step_total: usize,
    focus_summary: String,
    tool_summary: String,
    turn_started_at: Option<Instant>,
    conversation_started_at: Instant,
    run_phase: RunPhase,
    live_status_kind: LiveStatusKind,
    has_ctx_data: bool,
    ctx_known: bool,
    model_short: String,
    model_family: String,
    tool_category: String,
    subagent_count: usize,
    turn_tool_count: u32,
    thinking_effort: String,
    live_status: String,
    session_title: String,
    total_prompt_k: u64,
    ctx_pct: f32,
    cache_hit_pct: f32,
    delta_k: f32,
}

impl ConversationContext {
    fn new(now: Instant) -> Self {
        Self {
            lang_stack: "unknown".into(),
            error_streak: 0,
            recent_error: String::new(),
            last_tool: String::new(),
            last_command: String::new(),
            touched_files: VecDeque::with_capacity(10),
            project_name: String::new(),
            active_step: String::new(),
            step_done: 0,
            step_total: 0,
            focus_summary: String::new(),
            tool_summary: String::new(),
            turn_started_at: None,
            conversation_started_at: now,
            run_phase: RunPhase::Idle,
            live_status_kind: LiveStatusKind::None,
            has_ctx_data: false,
            ctx_known: false,
            model_short: String::new(),
            model_family: String::new(),
            tool_category: String::new(),
            subagent_count: 0,
            turn_tool_count: 0,
            thinking_effort: String::new(),
            live_status: String::new(),
            session_title: String::new(),
            total_prompt_k: 0,
            ctx_pct: 0.0,
            cache_hit_pct: 0.0,
            delta_k: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetPosture {
    Grounded,
    PerchedWindow,
    SidePeekLeft,
    SidePeekRight,
    CornerRest,
    Dragged,
}

impl PetPosture {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Grounded => "grounded",
            Self::PerchedWindow => "perched_window",
            Self::SidePeekLeft => "side_peek_left",
            Self::SidePeekRight => "side_peek_right",
            Self::CornerRest => "corner_rest",
            Self::Dragged => "dragged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetActivity {
    Idle,
    Working,
    Happy,
    ErrorShock,
    Sleeping,
    Strolling,
    Playing,
}

impl PetActivity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Happy => "happy",
            Self::ErrorShock => "error_shock",
            Self::Sleeping => "sleeping",
            Self::Strolling => "strolling",
            Self::Playing => "playing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expression {
    Smile,
    Calm,
    Surprised,
    Shy,
    Pout,
    WinkLaugh,
    Serious,
    Aggrieved,
    Jitome,
    Smug,
    Starry,
    Drowsy,
    Dizzy,
    Redhot,
    Coaxed,
}

impl Expression {
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "smile" => Some(Self::Smile),
            "calm" => Some(Self::Calm),
            "surprised" => Some(Self::Surprised),
            "shy" => Some(Self::Shy),
            "pout" => Some(Self::Pout),
            "wink_laugh" => Some(Self::WinkLaugh),
            "serious" => Some(Self::Serious),
            "aggrieved" => Some(Self::Aggrieved),
            "jitome" => Some(Self::Jitome),
            "smug" => Some(Self::Smug),
            "starry" => Some(Self::Starry),
            "drowsy" => Some(Self::Drowsy),
            "dizzy" => Some(Self::Dizzy),
            "redhot" => Some(Self::Redhot),
            "coaxed" => Some(Self::Coaxed),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Smile => "smile",
            Self::Calm => "calm",
            Self::Surprised => "surprised",
            Self::Shy => "shy",
            Self::Pout => "pout",
            Self::WinkLaugh => "wink_laugh",
            Self::Serious => "serious",
            Self::Aggrieved => "aggrieved",
            Self::Jitome => "jitome",
            Self::Smug => "smug",
            Self::Starry => "starry",
            Self::Drowsy => "drowsy",
            Self::Dizzy => "dizzy",
            Self::Redhot => "redhot",
            Self::Coaxed => "coaxed",
        }
    }

    pub fn is_working_steady(self) -> bool {
        matches!(
            self,
            Self::Serious | Self::Calm | Self::Jitome | Self::Starry | Self::Smug
        )
    }
}

#[derive(Debug, Clone)]
pub struct FactBag {
    pub scalars: HashMap<String, String>,
    pub numbers: HashMap<String, f64>,
}

impl FactBag {
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.scalars.get(key).map(String::as_str)
    }

    pub fn get_num(&self, key: &str) -> Option<f64> {
        self.numbers.get(key).copied()
    }
}

pub struct FactAggregator {
    pub lang_stack: String,
    pub error_streak: u32,
    pub recent_error: String,
    pub last_tool: String,
    pub last_command: String,
    pub touched_files: VecDeque<String>,
    pub delta_k: f32,
    pub ctx_pct: f32,
    pub cache_hit_pct: f32,
    pub quota_pct: Option<f32>,
    pub quota_reset_at: Option<DateTime<Utc>>,
    pub quota_window_label: &'static str,
    pub hud_hidden: bool,
    pub privacy_mode: bool,
    pub has_ctx_data: bool,
    pub ctx_known: bool,
    pub has_quota_data: bool,
    pub model_short: String,
    pub model_family: String,
    pub tool_category: String,
    pub active_sessions: usize,
    pub subagent_count: usize,
    pub turn_tool_count: u32,
    pub quota_mood: String,
    pub quota_reset_soon: bool,
    pub active_outfit: String,
    pub poke_anger: u32,
    pub last_poke: Option<Instant>,
    pub is_sulking: bool,
    pub session_started_at: Instant,
    pub conversation_started_at: Instant,
    pub turn_started_at: Option<Instant>,
    pub run_phase: RunPhase,
    pub live_status_kind: LiveStatusKind,
    pub project_name: String,
    pub thinking_effort: String,
    pub live_status: String,
    pub session_title: String,
    pub active_step: String,
    pub step_done: usize,
    pub step_total: usize,
    pub focus_summary: String,
    pub tool_summary: String,
    pub total_prompt_k: u64,
    pub quota_reset: String,
    pub quota_weekly_pct: Option<f32>,
    pub headpat_combo: u32,
    pub posture: PetPosture,
    pub activity: PetActivity,
    pub expression: Expression,
    pub last_activity: Instant,
    pub last_headpat: Option<Instant>,
    pub activity_until: Option<Instant>,
    active_session_key: String,
    sessions: HashMap<String, ConversationContext>,
}

impl Default for FactAggregator {
    fn default() -> Self {
        Self::new()
    }
}

impl FactAggregator {
    pub fn new() -> Self {
        Self {
            lang_stack: "unknown".into(),
            error_streak: 0,
            recent_error: String::new(),
            last_tool: String::new(),
            last_command: String::new(),
            touched_files: VecDeque::with_capacity(10),
            delta_k: 0.0,
            ctx_pct: 0.0,
            cache_hit_pct: 0.0,
            quota_pct: None,
            quota_reset_at: None,
            quota_window_label: "5h",
            hud_hidden: false,
            privacy_mode: false,
            has_ctx_data: false,
            ctx_known: false,
            has_quota_data: false,
            model_short: String::new(),
            model_family: String::new(),
            tool_category: String::new(),
            active_sessions: 0,
            subagent_count: 0,
            turn_tool_count: 0,
            quota_mood: "unknown".into(),
            quota_reset_soon: false,
            active_outfit: "default".into(),
            poke_anger: 0,
            last_poke: None,
            is_sulking: false,
            session_started_at: Instant::now(),
            conversation_started_at: Instant::now(),
            turn_started_at: None,
            run_phase: RunPhase::Idle,
            live_status_kind: LiveStatusKind::None,
            project_name: String::new(),
            thinking_effort: String::new(),
            live_status: String::new(),
            session_title: String::new(),
            active_step: String::new(),
            step_done: 0,
            step_total: 0,
            focus_summary: String::new(),
            tool_summary: String::new(),
            total_prompt_k: 0,
            quota_reset: String::new(),
            quota_weekly_pct: None,
            headpat_combo: 0,
            posture: PetPosture::CornerRest,
            activity: PetActivity::Idle,
            expression: Expression::Smile,
            last_activity: Instant::now(),
            last_headpat: None,
            activity_until: None,
            active_session_key: String::new(),
            sessions: HashMap::new(),
        }
    }

    pub fn switch_session(&mut self, session_key: &str) {
        if self.active_session_key == session_key {
            return;
        }
        // Save current active context before switching.
        if !self.active_session_key.is_empty() {
            if self.sessions.len() >= 32 && !self.sessions.contains_key(&self.active_session_key) {
                if let Some(oldest_key) = self
                    .sessions
                    .iter()
                    .min_by_key(|(_, c)| c.conversation_started_at)
                    .map(|(k, _)| k.clone())
                {
                    self.sessions.remove(&oldest_key);
                }
            }
            self.sessions.insert(
                self.active_session_key.clone(),
                ConversationContext {
                    lang_stack: self.lang_stack.clone(),
                    error_streak: self.error_streak,
                    recent_error: self.recent_error.clone(),
                    last_tool: self.last_tool.clone(),
                    last_command: self.last_command.clone(),
                    touched_files: self.touched_files.clone(),
                    project_name: self.project_name.clone(),
                    active_step: self.active_step.clone(),
                    step_done: self.step_done,
                    step_total: self.step_total,
                    focus_summary: self.focus_summary.clone(),
                    tool_summary: self.tool_summary.clone(),
                    turn_started_at: self.turn_started_at,
                    conversation_started_at: self.conversation_started_at,
                    run_phase: self.run_phase,
                    live_status_kind: self.live_status_kind.clone(),
                    has_ctx_data: self.has_ctx_data,
                    ctx_known: self.ctx_known,
                    model_short: self.model_short.clone(),
                    model_family: self.model_family.clone(),
                    tool_category: self.tool_category.clone(),
                    subagent_count: self.subagent_count,
                    turn_tool_count: self.turn_tool_count,
                    thinking_effort: self.thinking_effort.clone(),
                    live_status: self.live_status.clone(),
                    session_title: self.session_title.clone(),
                    total_prompt_k: self.total_prompt_k,
                    ctx_pct: self.ctx_pct,
                    cache_hit_pct: self.cache_hit_pct,
                    delta_k: self.delta_k,
                },
            );
        }

        let ctx = self
            .sessions
            .get(session_key)
            .cloned()
            .unwrap_or_else(|| ConversationContext::new(Instant::now()));
        self.active_session_key = session_key.to_string();
        self.lang_stack = ctx.lang_stack;
        self.error_streak = ctx.error_streak;
        self.recent_error = ctx.recent_error;
        self.last_tool = ctx.last_tool;
        self.last_command = ctx.last_command;
        self.touched_files = ctx.touched_files;
        self.project_name = ctx.project_name;
        self.active_step = ctx.active_step;
        self.step_done = ctx.step_done;
        self.step_total = ctx.step_total;
        self.focus_summary = ctx.focus_summary;
        self.tool_summary = ctx.tool_summary;
        self.turn_started_at = ctx.turn_started_at;
        self.conversation_started_at = ctx.conversation_started_at;
        self.session_started_at = ctx.conversation_started_at;
        self.run_phase = ctx.run_phase;
        self.live_status_kind = ctx.live_status_kind;
        self.has_ctx_data = ctx.has_ctx_data;
        self.ctx_known = ctx.ctx_known;
        self.model_short = ctx.model_short;
        self.model_family = ctx.model_family;
        self.tool_category = ctx.tool_category;
        self.subagent_count = ctx.subagent_count;
        self.turn_tool_count = ctx.turn_tool_count;
        self.thinking_effort = ctx.thinking_effort;
        self.live_status = ctx.live_status;
        self.session_title = ctx.session_title;
        self.total_prompt_k = ctx.total_prompt_k;
        self.ctx_pct = ctx.ctx_pct;
        self.cache_hit_pct = ctx.cache_hit_pct;
        self.delta_k = ctx.delta_k;
    }

    pub fn clear_disconnected_session(&mut self) {
        self.has_ctx_data = false;
        self.ctx_known = false;
        self.lang_stack = "unknown".into();
        let now = Instant::now();
        self.conversation_started_at = now;
        self.session_started_at = now;
        self.model_short.clear();
        self.model_family.clear();
        self.tool_category.clear();
        self.subagent_count = 0;
        self.turn_tool_count = 0;
        self.thinking_effort.clear();
        self.live_status.clear();
        self.live_status_kind = LiveStatusKind::None;
        self.session_title.clear();
        self.total_prompt_k = 0;
        self.ctx_pct = 0.0;
        self.cache_hit_pct = 0.0;
        self.delta_k = 0.0;
        self.run_phase = RunPhase::Idle;
        self.turn_started_at = None;
        self.error_streak = 0;
        self.recent_error.clear();
        self.active_step.clear();
        self.step_done = 0;
        self.step_total = 0;
        self.focus_summary.clear();
        self.tool_summary.clear();
        self.last_tool.clear();
        self.last_command.clear();
        self.touched_files.clear();
        self.project_name.clear();
        self.active_session_key.clear();
    }

    pub fn active_session_key(&self) -> &str {
        &self.active_session_key
    }

    pub fn is_perched(&self) -> bool {
        self.posture == PetPosture::PerchedWindow
    }

    pub fn is_side_peeking(&self) -> bool {
        matches!(self.posture, PetPosture::SidePeekLeft | PetPosture::SidePeekRight)
    }

    pub fn is_window_attached(&self) -> bool {
        self.is_perched() || self.is_side_peeking()
    }

    pub fn is_sleeping(&self) -> bool {
        self.activity == PetActivity::Sleeping
    }

    pub fn update_metrics(&mut self, m: &TranscriptMetrics) {
        self.ctx_pct = m.ctx_pct;
        self.cache_hit_pct = m.cache_hit_pct;
        self.delta_k = m.delta_k;
        self.has_ctx_data = m.has_data;
        self.ctx_known = m.ctx_known;
        self.model_short = m.model_short.clone();
        self.model_family = m.model_family.clone();
        self.tool_category = m.tool_category.clone();
        self.active_sessions = m.active_sessions;
        self.subagent_count = m.subagent_count;
        self.turn_tool_count = m.turn_tool_count;
        self.thinking_effort = m.thinking_effort.clone();
        self.live_status = m.live_status.clone();
        self.live_status_kind = m.live_status_kind.clone();
        self.session_title = m.session_title.clone();
        self.total_prompt_k = m.total_prompt_tokens / 1000;
        self.run_phase = m.run_phase;
    }

    /// Updates visual activity/expression for live transcript stream without altering `posture`.
    pub fn mark_live_agy_state(&mut self, working: bool, is_error: bool, is_done: bool) {
        let now = Instant::now();
        self.last_activity = now;
        // Always keep logical turn/phase state updated even while being dragged.
        if is_error {
            self.run_phase = RunPhase::Error;
        } else if is_done {
            self.turn_started_at = None;
            self.run_phase = RunPhase::Idle;
        } else if working {
            if self.turn_started_at.is_none() {
                self.turn_started_at = Some(now);
            }
            if self.run_phase != RunPhase::WaitingInput {
                self.run_phase = RunPhase::Running;
            }
        }
        if self.posture == PetPosture::Dragged {
            return;
        }
        if is_error {
            self.activity = PetActivity::ErrorShock;
            self.expression = Expression::Surprised;
            self.activity_until = Some(now + Duration::from_secs(5));
        } else if is_done {
            self.activity = PetActivity::Happy;
            self.expression = if self.cache_hit_pct >= 0.65 {
                Expression::Smug
            } else {
                Expression::WinkLaugh
            };
            self.activity_until = Some(now + Duration::from_secs(4));
        } else if working {
            let was_working = self.activity == PetActivity::Working;
            self.activity = PetActivity::Working;
            if !was_working || !self.expression.is_working_steady() {
                self.expression = if self.error_streak > 0 || self.ctx_pct >= 0.72 {
                    Expression::Jitome
                } else {
                    Expression::Serious
                };
            }
            self.activity_until = Some(now + Duration::from_secs(12));
        }
    }

    pub fn update_quota(&mut self, q: &QuotaStatus) {
        let primary = q.resolve_primary(&self.model_family);
        self.has_quota_data = q.available && primary.is_some();
        if let Some(p) = primary {
            self.quota_pct = Some(p.pct);
            self.quota_window_label = p.window_label;
            self.quota_reset_at = p.reset_at;
            self.quota_reset = p
                .reset_at
                .map(|dt| format_countdown_from(dt, Utc::now(), Lang::Zh))
                .unwrap_or_default();
            self.quota_weekly_pct = if p.secondary_label == "Wk" {
                p.secondary_pct
            } else {
                None
            };
        } else {
            self.quota_pct = None;
            self.quota_window_label = "5h";
            self.quota_reset_at = None;
            self.quota_reset.clear();
            self.quota_weekly_pct = None;
        }
        self.quota_mood = match self.quota_pct {
            None => "unknown".into(),
            Some(p) if p <= 0.005 => "empty".into(),
            Some(p) if p <= 0.12 => "critical".into(),
            Some(p) if p <= 0.30 => "low".into(),
            Some(_) => "ok".into(),
        };
        self.recompute_quota_reset_soon(Utc::now());
    }

    pub fn recompute_quota_reset_soon(&mut self, now: DateTime<Utc>) {
        if let Some(dt) = self.quota_reset_at {
            self.quota_reset = format_countdown_from(dt, now, Lang::Zh);
            let secs = (dt - now).num_seconds();
            self.quota_reset_soon =
                secs > 0 && secs <= 30 * 60 && matches!(self.quota_pct, Some(p) if p <= 0.35);
        } else {
            let reset_mins = parse_reset_minutes(&self.quota_reset);
            self.quota_reset_soon =
                matches!((self.quota_pct, reset_mins), (Some(p), Some(m)) if p <= 0.35 && m > 0 && m <= 30);
        }
    }

    pub fn record_transcript_command(&mut self, cmd: &str) {
        self.last_tool = "run_command".into();
        let short = shorten_command(cmd);
        if !short.is_empty() {
            self.last_command = short;
        }
        self.detect_lang_from_cmd(cmd);
    }

    pub fn record_transcript_file(&mut self, tool_name: &str, fp: &str) {
        self.last_tool = tool_name.to_string();
        let p = Path::new(fp);
        if let Some(base) = p.file_name().and_then(|s| s.to_str()) {
            let trimmed = base.trim();
            if !trimmed.is_empty() {
                self.push_touched_file(trimmed);
                self.detect_lang_from_file(trimmed);
            }
        }
        if let Some(proj) = infer_project_from_path(p) {
            self.project_name = proj;
        }
    }

    pub fn record_transcript_error(&mut self, err_text: &str) {
        self.error_streak = self.error_streak.saturating_add(1);
        let trimmed = err_text.trim();
        if !trimmed.is_empty() {
            self.recent_error = trimmed.chars().take(64).collect();
        }
    }

    pub fn clear_transcript_error(&mut self) {
        self.error_streak = 0;
        self.recent_error.clear();
    }

    /// Updates activity/expression cleanly WITHOUT altering `posture`.
    pub fn ingest_hook(&mut self, payload: &HookPayload) -> String {
        let now = Instant::now();
        self.last_activity = now;
        let kind = payload.kind();

        if let Some(proj_path) = payload
            .workspace_paths
            .first()
            .map(String::as_str)
            .or(payload.cwd.as_deref())
        {
            if let Some(name) = Path::new(proj_path).file_name().and_then(|s| s.to_str()) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    self.project_name = trimmed.to_string();
                }
            }
        }

        if let Some(tc) = &payload.tool_call {
            self.last_tool = tc.name.clone();
            if let Some(cmd) = tc.command_line() {
                self.last_command = shorten_command(cmd);
                self.detect_lang_from_cmd(cmd);
            }
            if let Some(fp) = tc.file_path() {
                let base = Path::new(fp)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(fp)
                    .to_string();
                self.push_touched_file(&base);
                self.detect_lang_from_file(&base);
            }
        }

        match kind {
            HookEventKind::SessionStart => {
                self.error_streak = 0;
                self.recent_error.clear();
                if self.posture != PetPosture::Dragged {
                    self.activity = PetActivity::Happy;
                    self.expression = Expression::Smile;
                    self.activity_until = Some(now + Duration::from_secs(4));
                }
            }
            HookEventKind::PreInvocation | HookEventKind::PreToolUse => {
                if self.turn_started_at.is_none() {
                    self.turn_started_at = Some(now);
                }
                self.run_phase = RunPhase::Running;
                if self.posture != PetPosture::Dragged {
                    let was_working = self.activity == PetActivity::Working;
                    self.activity = PetActivity::Working;
                    if !was_working || !self.expression.is_working_steady() {
                        self.expression = if self.error_streak > 0 || self.ctx_pct >= 0.72 {
                            Expression::Jitome
                        } else {
                            Expression::Serious
                        };
                    }
                    self.activity_until = Some(now + Duration::from_secs(12));
                }
            }
            HookEventKind::PostToolUse => {
                let err_text = payload.error.as_deref().unwrap_or("").trim();
                if !err_text.is_empty() {
                    self.error_streak = self.error_streak.saturating_add(1);
                    self.recent_error = err_text.chars().take(64).collect();
                    if self.posture != PetPosture::Dragged {
                        self.activity = PetActivity::ErrorShock;
                        self.expression = if self.error_streak >= 3 {
                            Expression::Aggrieved
                        } else {
                            Expression::Surprised
                        };
                        self.activity_until = Some(now + Duration::from_secs(6));
                    }
                } else {
                    self.error_streak = 0;
                    self.recent_error.clear();
                }
            }
            HookEventKind::PostInvocation => {
                if self.activity == PetActivity::Working {
                    self.activity_until = Some(now + Duration::from_secs(6));
                }
            }
            HookEventKind::Stop => {
                let outcome = classify_stop_outcome(payload);
                match outcome {
                    StopOutcome::Continuing => {
                        self.run_phase = RunPhase::Running;
                        if self.posture != PetPosture::Dragged {
                            self.activity = PetActivity::Working;
                            self.activity_until = Some(now + Duration::from_secs(12));
                        }
                        return "StopContinuing".into();
                    }
                    StopOutcome::Error => {
                        self.turn_started_at = None;
                        self.run_phase = RunPhase::Error;
                        self.error_streak = self.error_streak.saturating_add(1);
                        let err_text = payload
                            .error
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                payload
                                    .termination_reason
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            });
                        if let Some(err) = err_text {
                            self.recent_error = err.chars().take(64).collect();
                        }
                        if self.posture != PetPosture::Dragged {
                            self.activity = PetActivity::ErrorShock;
                            self.expression = Expression::Pout;
                            self.activity_until = Some(now + Duration::from_secs(4));
                        }
                        return "StopError".into();
                    }
                    StopOutcome::Canceled => {
                        self.turn_started_at = None;
                        self.run_phase = RunPhase::Canceled;
                        if self.posture != PetPosture::Dragged {
                            self.activity = PetActivity::Idle;
                            self.expression = Expression::Calm;
                            self.activity_until = None;
                        }
                        return "StopCanceled".into();
                    }
                    StopOutcome::Success => {
                        self.turn_started_at = None;
                        self.run_phase = RunPhase::Idle;
                        if self.posture != PetPosture::Dragged {
                            self.activity = PetActivity::Happy;
                            self.expression = if self.cache_hit_pct >= 0.65 {
                                Expression::Smug
                            } else {
                                Expression::WinkLaugh
                            };
                            self.activity_until = Some(now + Duration::from_secs(4));
                        }
                        return "Stop".into();
                    }
                }
            }
            HookEventKind::Unknown(_) => {}
        }

        kind.as_str().to_string()
    }

    /// Headpat never changes `posture` (perched pet stays perched!).
    pub fn record_headpat(&mut self) -> String {
        let now = Instant::now();
        self.last_activity = now;
        let combo_window = Duration::from_secs(8);
        if self
            .last_headpat
            .map(|t| now.duration_since(t) <= combo_window)
            .unwrap_or(false)
        {
            self.headpat_combo = self.headpat_combo.saturating_add(1);
        } else {
            self.headpat_combo = 1;
        }
        self.last_headpat = Some(now);
        self.activity = PetActivity::Happy;
        if self.is_sulking {
            self.is_sulking = false;
            self.poke_anger = 0;
            self.expression = Expression::Coaxed;
            self.activity_until = Some(now + Duration::from_secs(4));
            return "PokeCoax".into();
        }
        self.poke_anger = self.poke_anger.saturating_sub(1);
        self.expression = if self.headpat_combo >= 3 {
            Expression::Coaxed
        } else {
            Expression::Shy
        };
        self.activity_until = Some(now + Duration::from_secs(4));
        "UserHeadpat".into()
    }

    /// Escalating poke reaction: Surprised -> Annoyed -> Puffed -> Redhot (enters sulk) -> Sulk.
    pub fn record_poke(&mut self) -> &'static str {
        let now = Instant::now();
        self.last_activity = now;
        if self.is_sulking {
            self.last_poke = Some(now);
            self.activity = PetActivity::ErrorShock;
            self.expression = Expression::Pout;
            self.activity_until = Some(now + Duration::from_secs(4));
            return "PokeSulk";
        }
        let decayed = self
            .last_poke
            .map(|t| now.duration_since(t) > Duration::from_secs(18))
            .unwrap_or(true);
        if decayed {
            self.poke_anger = 1;
        } else {
            self.poke_anger = (self.poke_anger + 1).min(4);
        }
        self.last_poke = Some(now);
        match self.poke_anger {
            1 => {
                self.activity = PetActivity::ErrorShock;
                self.expression = Expression::Surprised;
                self.activity_until = Some(now + Duration::from_secs(2));
                "PokeSurprised"
            }
            2 => {
                self.activity = PetActivity::ErrorShock;
                self.expression = Expression::Jitome;
                self.activity_until = Some(now + Duration::from_secs(3));
                "PokeAnnoyed"
            }
            3 => {
                self.activity = PetActivity::ErrorShock;
                self.expression = Expression::Pout;
                self.activity_until = Some(now + Duration::from_secs(4));
                "PokePuffed"
            }
            _ => {
                self.is_sulking = true;
                self.activity = PetActivity::ErrorShock;
                self.expression = Expression::Redhot;
                self.activity_until = Some(now + Duration::from_secs(6));
                "PokeRedhot"
            }
        }
    }

    pub fn record_shaken(&mut self) -> &'static str {
        let now = Instant::now();
        self.last_activity = now;
        self.activity = PetActivity::ErrorShock;
        self.expression = Expression::Dizzy;
        self.activity_until = Some(now + Duration::from_secs(4));
        "PetShaken"
    }

    pub fn record_tail_poke(&mut self) -> String {
        let now = Instant::now();
        self.last_activity = now;
        self.activity = PetActivity::ErrorShock;
        self.expression = Expression::Pout;
        self.activity_until = Some(now + Duration::from_secs(3));
        "TailPoke".into()
    }

    pub fn record_window_shake(&mut self) -> String {
        let now = Instant::now();
        self.last_activity = now;
        self.activity = PetActivity::ErrorShock;
        self.expression = Expression::Surprised;
        self.activity_until = Some(now + Duration::from_secs(3));
        "WindowShake".into()
    }

    pub fn toggle_sleep(&mut self) -> String {
        let now = Instant::now();
        if self.activity == PetActivity::Sleeping {
            self.activity = PetActivity::Idle;
            self.expression = Expression::Smile;
            self.last_activity = now;
            self.activity_until = None;
            "Wake".into()
        } else {
            self.activity = PetActivity::Sleeping;
            self.expression = Expression::Calm;
            self.activity_until = None;
            "Sleep".into()
        }
    }

    pub fn tick_timers(&mut self, idle_sleep_secs: f32) -> Option<String> {
        let now = Instant::now();
        if self.posture == PetPosture::Dragged || self.activity == PetActivity::Sleeping {
            return None;
        }
        let idle = now.duration_since(self.last_activity).as_secs_f32();
        let active_run_fresh = self.run_phase == RunPhase::Running && idle < 600.0;

        if let Some(until) = self.activity_until {
            if now >= until {
                self.activity_until = None;
                if active_run_fresh {
                    self.activity = PetActivity::Working;
                    if !self.expression.is_working_steady() {
                        self.expression = if self.error_streak > 0 || self.ctx_pct >= 0.72 {
                            Expression::Jitome
                        } else {
                            Expression::Serious
                        };
                    }
                } else if self.run_phase == RunPhase::WaitingInput {
                    self.activity = PetActivity::Idle;
                    self.expression = Expression::Surprised;
                } else {
                    self.activity = PetActivity::Idle;
                    self.expression = Expression::Smile;
                }
            }
        }
        if active_run_fresh && self.activity == PetActivity::Idle && self.activity_until.is_none() {
            self.activity = PetActivity::Working;
            if !self.expression.is_working_steady() {
                self.expression = if self.error_streak > 0 || self.ctx_pct >= 0.72 {
                    Expression::Jitome
                } else {
                    Expression::Serious
                };
            }
        }
        if self.is_sulking {
            if self
                .last_poke
                .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(14))
            {
                self.is_sulking = false;
                self.poke_anger = 0;
                if self.activity == PetActivity::Idle {
                    self.expression = Expression::Calm;
                }
            }
        }
        if active_run_fresh || self.run_phase == RunPhase::WaitingInput || self.is_side_peeking() {
            return None;
        }
        if self.activity == PetActivity::Idle && idle >= idle_sleep_secs * 0.75 {
            self.expression = Expression::Drowsy;
        }
        if idle >= idle_sleep_secs {
            self.activity = PetActivity::Sleeping;
            self.expression = Expression::Calm;
            return Some("Sleep".into());
        }
        None
    }

    pub fn snapshot(&self, event_kind: &str) -> FactBag {
        let now_local = Local::now();
        let hour = now_local.hour() as f64;
        let idle_secs = Instant::now()
            .duration_since(self.last_activity)
            .as_secs_f64();

        let mut scalars = HashMap::new();
        scalars.insert("event_kind".into(), event_kind.to_string());
        scalars.insert("lang_stack".into(), self.lang_stack.clone());
        scalars.insert("last_tool".into(), self.last_tool.clone());
        let (
            safe_cmd,
            safe_file,
            safe_title,
            safe_step,
            safe_focus,
            safe_tool_sum,
            safe_project,
            safe_err,
            safe_status,
        ) = if self.privacy_mode {
            (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                if self.live_status_kind != LiveStatusKind::None {
                    crate::i18n::format_live_status(
                        &crate::i18n::sanitize_live_status_kind(&self.live_status_kind),
                        Lang::Zh,
                    )
                } else {
                    String::new()
                },
            )
        } else {
            (
                self.last_command.clone(),
                self.touched_files.back().cloned().unwrap_or_default(),
                self.session_title.clone(),
                self.active_step.clone(),
                self.focus_summary.clone(),
                self.tool_summary.clone(),
                self.project_name.clone(),
                self.recent_error.clone(),
                self.live_status.clone(),
            )
        };
        scalars.insert("last_command".into(), safe_cmd);
        scalars.insert("recent_error".into(), safe_err);
        scalars.insert("last_file".into(), safe_file);
        scalars.insert("posture".into(), self.posture.as_str().to_string());
        scalars.insert("activity".into(), self.activity.as_str().to_string());
        scalars.insert("active_mode".into(), self.activity.as_str().to_string());
        scalars.insert(
            "is_perched".into(),
            if self.is_perched() { "true" } else { "false" }.into(),
        );
        scalars.insert(
            "side_peek_side".into(),
            match self.posture {
                PetPosture::SidePeekLeft => "left",
                PetPosture::SidePeekRight => "right",
                _ => "",
            }
            .into(),
        );
        scalars.insert(
            "is_late_night".into(),
            if hour >= 23.0 || hour < 5.0 {
                "true"
            } else {
                "false"
            }
            .into(),
        );
        scalars.insert(
            "has_error".into(),
            if !self.recent_error.is_empty() {
                "true"
            } else {
                "false"
            }
            .into(),
        );
        scalars.insert(
            "hud_hidden".into(),
            if self.hud_hidden { "true" } else { "false" }.into(),
        );
        scalars.insert(
            "has_telemetry".into(),
            if self.has_ctx_data || self.has_quota_data {
                "true"
            } else {
                "false"
            }
            .into(),
        );
        scalars.insert("model_short".into(), self.model_short.clone());
        scalars.insert("model_family".into(), self.model_family.clone());
        scalars.insert("tool_category".into(), self.tool_category.clone());
        scalars.insert("quota_mood".into(), self.quota_mood.clone());
        scalars.insert("time_slot".into(), time_slot_for(now_local.hour()).into());
        let fest = festival_for(now_local.date_naive()).unwrap_or("");
        scalars.insert("festival".into(), fest.into());
        scalars.insert("outfit".into(), self.active_outfit.clone());
        scalars.insert(
            "is_friday_evening".into(),
            if is_friday_evening(now_local.date_naive(), now_local.hour()) {
                "true"
            } else {
                "false"
            }
            .into(),
        );
        scalars.insert(
            "is_sulking".into(),
            if self.is_sulking { "true" } else { "false" }.into(),
        );
        scalars.insert("project_name".into(), safe_project);
        scalars.insert("thinking_effort".into(), self.thinking_effort.clone());
        scalars.insert("live_status".into(), safe_status);
        scalars.insert("quota_window".into(), self.quota_window_label.to_string());
        let live_reset = self
            .quota_reset_at
            .map(|dt| format_countdown_from(dt, Utc::now(), Lang::Zh))
            .unwrap_or_else(|| self.quota_reset.clone());
        scalars.insert("quota_reset".into(), live_reset);
        scalars.insert("session_title".into(), safe_title);
        scalars.insert("active_step".into(), safe_step);
        scalars.insert("focus_summary".into(), safe_focus);
        scalars.insert("tool_summary".into(), safe_tool_sum);
        let step_progress = if self.step_total > 0 {
            format!("{}/{}", self.step_done, self.step_total)
        } else {
            String::new()
        };
        scalars.insert("step_progress".into(), step_progress);

        let mut numbers = HashMap::new();
        numbers.insert("error_streak".into(), self.error_streak as f64);
        numbers.insert("step_done".into(), self.step_done as f64);
        numbers.insert("step_total".into(), self.step_total as f64);
        numbers.insert("delta_k".into(), self.delta_k as f64);
        if self.ctx_known {
            numbers.insert("ctx_pct".into(), (self.ctx_pct * 100.0) as f64);
        }
        numbers.insert("cache_hit_pct".into(), (self.cache_hit_pct * 100.0) as f64);
        numbers.insert("total_k".into(), self.total_prompt_k as f64);
        if let Some(q) = self.quota_pct {
            numbers.insert("quota_pct".into(), (q * 100.0) as f64);
        }
        if let Some(w) = self.quota_weekly_pct {
            numbers.insert("quota_weekly_pct".into(), (w * 100.0) as f64);
        }
        numbers.insert("hour".into(), hour);
        numbers.insert("idle_secs".into(), idle_secs);
        numbers.insert("headpat_combo".into(), self.headpat_combo as f64);
        numbers.insert("active_sessions".into(), self.active_sessions as f64);
        numbers.insert("subagent_count".into(), self.subagent_count as f64);
        numbers.insert("turn_tool_count".into(), self.turn_tool_count as f64);
        numbers.insert("poke_anger".into(), self.poke_anger as f64);
        let session_mins = Instant::now()
            .duration_since(self.session_started_at)
            .as_secs_f64()
            / 60.0;
        numbers.insert("session_mins".into(), session_mins);
        let turn_secs = self
            .turn_started_at
            .map(|t| Instant::now().duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        numbers.insert("turn_secs".into(), turn_secs);

        FactBag { scalars, numbers }
    }

    fn push_touched_file(&mut self, name: &str) {
        if self.touched_files.back().map(String::as_str) == Some(name) {
            return;
        }
        if self.touched_files.len() >= 10 {
            self.touched_files.pop_front();
        }
        self.touched_files.push_back(name.to_string());
    }

    fn detect_lang_from_file(&mut self, name: &str) {
        let lower = name.to_ascii_lowercase();
        let lang = if lower.ends_with(".rs") || lower == "cargo.toml" {
            "rust"
        } else if lower.ends_with(".ts")
            || lower.ends_with(".tsx")
            || lower.ends_with(".js")
            || lower.ends_with(".jsx")
        {
            "typescript"
        } else if lower.ends_with(".py") {
            "python"
        } else if lower.ends_with(".go") {
            "go"
        } else {
            return;
        };
        self.lang_stack = lang.into();
    }

    fn detect_lang_from_cmd(&mut self, cmd: &str) {
        let lower = cmd.to_ascii_lowercase();
        if lower.contains("cargo") || lower.contains("rustc") {
            self.lang_stack = "rust".into();
        } else if lower.contains("npm") || lower.contains("pnpm") || lower.contains("tsc") {
            self.lang_stack = "typescript".into();
        } else if lower.contains("pytest") || lower.contains("python") {
            self.lang_stack = "python".into();
        } else if lower.contains("go test") || lower.contains("go build") {
            self.lang_stack = "go".into();
        }
    }
}

pub fn classify_stop_outcome(payload: &HookPayload) -> StopOutcome {
    if payload.continuation_active == Some(true) || payload.fully_idle == Some(false) {
        return StopOutcome::Continuing;
    }
    let reason = payload
        .termination_reason
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if matches!(reason.as_str(), "ERROR" | "FAILED" | "TIMEOUT" | "MAX_STEPS")
        || payload
            .error
            .as_deref()
            .map(|e| !e.trim().is_empty())
            .unwrap_or(false)
    {
        return StopOutcome::Error;
    }
    if matches!(reason.as_str(), "USER_CANCELED" | "USER_CANCELLED" | "CANCELLED" | "CANCELED" | "ABORTED") {
        return StopOutcome::Canceled;
    }
    StopOutcome::Success
}

pub fn parse_reset_minutes(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if t == "即将刷新" || t.eq_ignore_ascii_case("soon") {
        return Some(0);
    }
    if t == "<1m" {
        return Some(1);
    }
    if t.contains('d') {
        return None;
    }
    if let Some((h_str, rest)) = t.split_once('h') {
        let h: i64 = h_str.trim().parse().ok()?;
        let m: i64 = rest.trim_end_matches('m').trim().parse().unwrap_or(0);
        return Some(h * 60 + m);
    }
    if let Some(m_str) = t.strip_suffix('m') {
        return m_str.trim().parse().ok();
    }
    None
}

pub fn time_slot_for(hour: u32) -> &'static str {
    match hour {
        5..=10 => "morning",
        11..=13 => "noon",
        14..=17 => "afternoon",
        18..=22 => "evening",
        2..=4 => "dawn",
        _ => "night",
    }
}

pub fn is_friday_evening(date: NaiveDate, hour: u32) -> bool {
    date.weekday() == chrono::Weekday::Fri && hour >= 17
}

pub fn is_winter_season(date: NaiveDate) -> bool {
    let m = date.month();
    let d = date.day();
    (m == 12 && d >= 20) || m == 1 || (m == 2 && d <= 20)
}

pub fn festival_for(date: NaiveDate) -> Option<&'static str> {
    let m = date.month();
    let d = date.day();
    if m == 10 && d == 31 {
        return Some("fest_halloween");
    }
    if m == 12 && (d == 24 || d == 25) {
        return Some("fest_christmas");
    }
    if m == 1 && d == 1 {
        return Some("fest_newyear");
    }
    if m == 10 && d == 1 {
        return Some("fest_national");
    }
    let iso = format!("{:04}-{:02}-{:02}", date.year(), m, d);
    match iso.as_str() {
        "2026-02-17" | "2027-02-06" | "2028-01-26" | "2029-02-13" | "2030-02-03" => {
            Some("fest_spring")
        }
        "2026-03-03" | "2027-02-20" | "2028-02-09" | "2029-02-27" | "2030-02-17" => {
            Some("fest_lantern")
        }
        "2026-06-19" | "2027-06-09" | "2028-05-28" | "2029-06-16" | "2030-06-05" => {
            Some("fest_dragonboat")
        }
        "2026-09-25" | "2027-09-15" | "2028-10-03" | "2029-09-22" | "2030-09-12" => {
            Some("fest_midautumn")
        }
        _ => None,
    }
}

fn infer_project_from_path(path: &Path) -> Option<String> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "src" | "assets" | "tests" | "plugin" | "docs" | "scripts" | "crates" | "packages"
        ) {
            if let Some(root_name) = dir
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
            {
                let trimmed = root_name.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        cur = dir.parent();
    }
    None
}

fn is_shell_preamble_segment(seg: &str) -> bool {
    let s = seg.trim();
    if s.is_empty() {
        return true;
    }
    // PowerShell variable / env assignments, type accelerators like `[Console]::...`, comments
    if s.starts_with('$') || s.starts_with('[') || s.starts_with('#') || s.starts_with('@') {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    let first_word = lower.split_whitespace().next().unwrap_or("");
    if matches!(
        first_word,
        "cd" | "set-location" | "sl" | "pushd" | "popd" | "chcp" | "export" | "set" | "if" | "else"
    ) {
        return true;
    }
    // POSIX `KEY=VAL` assignment without a following command
    if first_word.contains('=') && !first_word.starts_with('-') {
        return true;
    }
    false
}

fn unwrap_shell_wrapper(seg: &str) -> &str {
    let trimmed = seg.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["cmd /c ", "cmd.exe /c "] {
        if lower.starts_with(prefix) {
            let inner = trimmed[prefix.len()..].trim();
            return inner.trim_matches('"').trim_matches('\'').trim();
        }
    }
    trimmed
}

fn shorten_command(cmd: &str) -> String {
    let mut chosen = "";
    for line in cmd.lines() {
        for part in line.split(';') {
            for sub in part.split("&&") {
                let candidate = unwrap_shell_wrapper(sub);
                if !is_shell_preamble_segment(candidate) {
                    chosen = candidate;
                    break;
                }
            }
            if !chosen.is_empty() {
                break;
            }
        }
        if !chosen.is_empty() {
            break;
        }
    }

    if chosen.is_empty() {
        return String::new();
    }

    let cleaned = chosen
        .trim_end_matches("2>&1")
        .trim_end_matches("1>&2")
        .trim();
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() <= 24 {
        cleaned.to_string()
    } else {
        let prefix: String = chars[..21].iter().collect();
        format!("{prefix}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorten_command_skips_powershell_preamble_and_unwraps_cmd() {
        let ps = "$ErrorActionPreference = 'Stop'; $msvc = 'C:\\VS'; $env:PATH = \"$msvc;$env:PATH\"; cmd /c \"cargo test --offline 2>&1\"";
        assert_eq!(shorten_command(ps), "cargo test --offline");

        let only_vars = "$ErrorActionPreference = 'Stop'; $x = 1; [Console]::OutputEncoding = [Text.Encoding]::UTF8";
        assert_eq!(shorten_command(only_vars), "");

        let cd_then_build = "Set-Location d:\\proj; npm run build";
        assert_eq!(shorten_command(cd_then_build), "npm run build");
    }

    #[test]
    fn headpat_and_hooks_do_not_teleport_perched_posture() {
        let mut agg = FactAggregator::new();
        agg.posture = PetPosture::PerchedWindow;

        agg.record_headpat();
        assert_eq!(agg.posture, PetPosture::PerchedWindow);
        assert_eq!(agg.activity, PetActivity::Happy);

        let payload = HookPayload::parse_json(r#"{"hookEventName":"PreToolUse"}"#).unwrap();
        agg.ingest_hook(&payload);
        assert_eq!(agg.posture, PetPosture::PerchedWindow);
        assert_eq!(agg.activity, PetActivity::Working);

        agg.toggle_sleep();
        assert_eq!(agg.posture, PetPosture::PerchedWindow);
        assert_eq!(agg.activity, PetActivity::Sleeping);
    }

    #[test]
    fn working_hooks_do_not_flicker_expression_or_reset_posture() {
        let mut agg = FactAggregator::new();
        agg.posture = PetPosture::PerchedWindow;
        agg.cache_hit_pct = 0.85;

        let pre_inv = HookPayload::parse_json(r#"{"hookEventName":"PreInvocation"}"#).unwrap();
        agg.ingest_hook(&pre_inv);
        assert_eq!(agg.activity, PetActivity::Working);
        assert_eq!(agg.expression, Expression::Serious);

        agg.expression = Expression::Starry;
        let pre_tool = HookPayload::parse_json(r#"{"hookEventName":"PreToolUse"}"#).unwrap();
        agg.ingest_hook(&pre_tool);
        assert_eq!(agg.expression, Expression::Starry);

        let post_inv = HookPayload::parse_json(r#"{"hookEventName":"PostInvocation"}"#).unwrap();
        agg.ingest_hook(&post_inv);
        assert_eq!(agg.expression, Expression::Starry);

        let stop = HookPayload::parse_json(r#"{"hookEventName":"Stop"}"#).unwrap();
        agg.ingest_hook(&stop);
        assert_eq!(agg.activity, PetActivity::Happy);
        assert_eq!(agg.expression, Expression::Smug);
        assert_eq!(agg.posture, PetPosture::PerchedWindow);
        assert!(agg.turn_started_at.is_none());
    }

    #[test]
    fn poke_escalation_coax_and_shake_state_transitions() {
        let mut agg = FactAggregator::new();
        assert_eq!(agg.record_poke(), "PokeSurprised");
        assert_eq!(agg.record_poke(), "PokeAnnoyed");
        assert_eq!(agg.record_poke(), "PokePuffed");
        assert_eq!(agg.record_poke(), "PokeRedhot");
        assert_eq!(agg.expression, Expression::Redhot);
        assert!(agg.is_sulking);
        assert_eq!(agg.record_poke(), "PokeSulk");
        assert_eq!(agg.record_headpat(), "PokeCoax");
        assert_eq!(agg.expression, Expression::Coaxed);
        assert!(!agg.is_sulking);
        assert_eq!(agg.record_headpat(), "UserHeadpat");
        assert_eq!(agg.record_shaken(), "PetShaken");
        assert_eq!(agg.expression, Expression::Dizzy);
    }

    #[test]
    fn calendar_time_slot_and_reset_parsing_helpers() {
        assert_eq!(parse_reset_minutes("即将刷新"), Some(0));
        assert_eq!(parse_reset_minutes("soon"), Some(0));
        assert_eq!(parse_reset_minutes("25m"), Some(25));
        assert_eq!(parse_reset_minutes("1h 15m"), Some(75));
        assert_eq!(parse_reset_minutes("2d 3h"), None);

        assert_eq!(time_slot_for(7), "morning");
        assert_eq!(time_slot_for(12), "noon");
        assert_eq!(time_slot_for(15), "afternoon");
        assert_eq!(time_slot_for(20), "evening");
        assert_eq!(time_slot_for(23), "night");
        assert_eq!(time_slot_for(3), "dawn");

        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert!(is_friday_evening(fri, 18));
        assert!(!is_friday_evening(fri, 10));

        assert!(is_winter_season(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()));
        assert!(is_winter_season(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()));
        assert!(!is_winter_season(NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()));

        assert_eq!(
            festival_for(NaiveDate::from_ymd_opt(2026, 10, 31).unwrap()),
            Some("fest_halloween")
        );
        assert_eq!(
            festival_for(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap()),
            Some("fest_christmas")
        );
        assert_eq!(
            festival_for(NaiveDate::from_ymd_opt(2026, 2, 17).unwrap()),
            Some("fest_spring")
        );
        assert_eq!(
            festival_for(NaiveDate::from_ymd_opt(2026, 9, 25).unwrap()),
            Some("fest_midautumn")
        );
        assert_eq!(festival_for(NaiveDate::from_ymd_opt(2026, 4, 8).unwrap()), None);
    }

    #[test]
    fn audit_session_isolation_cancel_outcome_dragged_and_privacy() {
        let mut agg = FactAggregator::new();
        agg.switch_session("sess-a");
        agg.project_name = "alpha".into();
        agg.error_streak = 3;
        agg.last_command = "cargo test".into();
        agg.record_transcript_file("edit_file", "d:\\proj\\secret.rs");
        agg.session_title = "Private Task".into();
        agg.active_step = "Editing secret".into();
        agg.focus_summary = "Sensitive focus".into();
        agg.tool_summary = "Sensitive tool".into();

        // Privacy mode blanks sensitive snapshot fields
        agg.privacy_mode = true;
        let priv_snap = agg.snapshot("IdleTick");
        assert_eq!(priv_snap.get_str("last_command"), Some(""));
        assert_eq!(priv_snap.get_str("last_file"), Some(""));
        assert_eq!(priv_snap.get_str("session_title"), Some(""));
        assert_eq!(priv_snap.get_str("active_step"), Some(""));
        assert_eq!(priv_snap.get_str("focus_summary"), Some(""));
        assert_eq!(priv_snap.get_str("tool_summary"), Some(""));
        agg.privacy_mode = false;

        // Switching sessions isolates project_name and error_streak
        agg.switch_session("sess-b");
        assert_eq!(agg.project_name, "");
        assert_eq!(agg.error_streak, 0);
        agg.switch_session("sess-a");
        assert_eq!(agg.project_name, "alpha");
        assert_eq!(agg.error_streak, 3);

        // Stop with USER_CANCELED yields StopCanceled and does not set Happy
        let canceled =
            HookPayload::parse_json(r#"{"hookEventName":"Stop","terminationReason":"USER_CANCELED"}"#)
                .unwrap();
        assert_eq!(agg.ingest_hook(&canceled), "StopCanceled");
        assert_ne!(agg.activity, PetActivity::Happy);

        // Dragged posture preserves turn_started_at and error_streak on hooks
        agg.posture = PetPosture::Dragged;
        agg.error_streak = 0;
        let pre = HookPayload::parse_json(r#"{"hookEventName":"PreInvocation"}"#).unwrap();
        agg.ingest_hook(&pre);
        assert!(agg.turn_started_at.is_some());
        let err_post =
            HookPayload::parse_json(r#"{"hookEventName":"PostToolUse","error":"boom"}"#).unwrap();
        agg.ingest_hook(&err_post);
        assert_eq!(agg.error_streak, 1);

        // tick_timers keeps Working while RunPhase::Running
        agg.posture = PetPosture::Grounded;
        agg.run_phase = RunPhase::Running;
        agg.activity = PetActivity::Idle;
        agg.activity_until = Some(Instant::now() - Duration::from_secs(1));
        agg.last_activity = Instant::now() - Duration::from_secs(300);
        assert!(agg.tick_timers(240.0).is_none());
        assert_eq!(agg.activity, PetActivity::Working);

        // Second-pass audit checks: privacy redacts project/error/status, ctx_known gates ctx_pct,
        // past-due quota reset clears reset_soon, Stop FAILED records recent_error, disconnect resets lang_stack.
        agg.privacy_mode = true;
        agg.project_name = "secret-proj".into();
        agg.recent_error = "secret err".into();
        agg.live_status_kind = crate::telemetry::transcript::LiveStatusKind::ToolReading("priv.rs".into());
        let ps = agg.snapshot("IdleTick");
        assert_eq!(ps.get_str("project_name"), Some(""));
        assert_eq!(ps.get_str("recent_error"), Some(""));
        assert_eq!(ps.get_str("live_status"), Some("阅读源码中"));
        agg.privacy_mode = false;

        agg.ctx_known = false;
        assert!(agg.snapshot("IdleTick").get_num("ctx_pct").is_none());

        agg.quota_pct = Some(0.10);
        agg.quota_reset_at = Some(Utc::now() - chrono::Duration::seconds(60));
        agg.recompute_quota_reset_soon(Utc::now());
        assert!(!agg.quota_reset_soon, "past-due reset must not stay reset_soon");

        let failed_stop =
            HookPayload::parse_json(r#"{"hookEventName":"Stop","terminationReason":"FAILED","error":"boom-stop"}"#)
                .unwrap();
        assert_eq!(agg.ingest_hook(&failed_stop), "StopError");
        assert_eq!(agg.recent_error, "boom-stop");

        let failed_no_err =
            HookPayload::parse_json(r#"{"hookEventName":"Stop","terminationReason":"TIMEOUT"}"#)
                .unwrap();
        assert_eq!(agg.ingest_hook(&failed_no_err), "StopError");
        assert_eq!(agg.recent_error, "TIMEOUT");

        // quota_weekly_pct is populated only when secondary_label == "Wk"
        agg.model_family = "gemini".into();
        let q_wk = QuotaStatus {
            available: true,
            gemini_5h: Some(0.6),
            gemini_weekly: Some(0.7),
            ..Default::default()
        };
        agg.update_quota(&q_wk);
        assert_eq!(agg.quota_weekly_pct, Some(0.7));

        let q_3p_sec = QuotaStatus {
            available: true,
            gemini_weekly: Some(0.7),
            third_party_5h: Some(0.4),
            ..Default::default()
        };
        agg.update_quota(&q_3p_sec);
        assert_eq!(agg.quota_weekly_pct, None);

        agg.model_family = "claude".into();
        let q_g5h_sec = QuotaStatus {
            available: true,
            gemini_5h: Some(0.5),
            third_party_weekly: Some(0.8),
            ..Default::default()
        };
        agg.update_quota(&q_g5h_sec);
        assert_eq!(agg.quota_weekly_pct, None);

        agg.lang_stack = "rust".into();
        agg.clear_disconnected_session();
        assert_eq!(agg.lang_stack, "unknown");

        // switch_session isolates transcript-sourced fields
        agg.switch_session("iso-a");
        agg.has_ctx_data = true;
        agg.ctx_known = true;
        agg.model_short = "Neon".into();
        agg.model_family = "gemini".into();
        agg.session_title = "Session A".into();
        agg.live_status = "Reading foo.rs".into();
        agg.ctx_pct = 0.75;
        agg.cache_hit_pct = 0.91;
        agg.switch_session("iso-b");
        assert!(!agg.has_ctx_data);
        assert_eq!(agg.session_title, "");
        assert_eq!(agg.model_short, "");
        assert_eq!(agg.live_status, "");
        assert_eq!(agg.ctx_pct, 0.0);
        assert_eq!(agg.cache_hit_pct, 0.0);
        agg.switch_session("iso-a");
        assert!(agg.has_ctx_data);
        assert_eq!(agg.session_title, "Session A");
        assert_eq!(agg.model_short, "Neon");
        assert_eq!(agg.live_status, "Reading foo.rs");
        assert!((agg.ctx_pct - 0.75).abs() < 1e-6);

        // tick_timers transitions Idle (activity_until: None, Running) into Working
        agg.posture = PetPosture::Grounded;
        agg.activity = PetActivity::Idle;
        agg.activity_until = None;
        agg.run_phase = RunPhase::Running;
        agg.last_activity = Instant::now();
        let _ = agg.tick_timers(240.0);
        assert_eq!(agg.activity, PetActivity::Working);

        assert_eq!(parse_reset_minutes("<1m"), Some(1));
    }

    #[test]
    fn side_peek_does_not_auto_sleep() {
        let mut agg = FactAggregator::new();
        agg.posture = PetPosture::SidePeekLeft;
        agg.activity = PetActivity::Idle;
        agg.expression = Expression::Smile;
        agg.last_activity = Instant::now() - Duration::from_secs(600);

        assert!(agg.tick_timers(240.0).is_none());
        assert_eq!(agg.activity, PetActivity::Idle);
        assert_ne!(agg.expression, Expression::Drowsy);

        agg.posture = PetPosture::CornerRest;
        assert_eq!(agg.tick_timers(240.0).as_deref(), Some("Sleep"));
        assert_eq!(agg.activity, PetActivity::Sleeping);
    }
}
