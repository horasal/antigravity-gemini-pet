use crate::hook::{HookEventKind, HookPayload};
use crate::telemetry::quota::QuotaStatus;
use crate::telemetry::transcript::TranscriptMetrics;
use chrono::{Datelike, Local, NaiveDate, Timelike};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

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
    pub hud_hidden: bool,
    pub has_ctx_data: bool,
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
    pub turn_started_at: Option<Instant>,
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
            hud_hidden: false,
            has_ctx_data: false,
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
            turn_started_at: None,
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
        }
    }

    pub fn is_perched(&self) -> bool {
        self.posture == PetPosture::PerchedWindow
    }

    pub fn is_side_peeking(&self) -> bool {
        matches!(self.posture, PetPosture::SidePeekLeft | PetPosture::SidePeekRight)
    }

    pub fn is_sleeping(&self) -> bool {
        self.activity == PetActivity::Sleeping
    }

    pub fn update_metrics(&mut self, m: &TranscriptMetrics) {
        self.ctx_pct = m.ctx_pct;
        self.cache_hit_pct = m.cache_hit_pct;
        self.delta_k = m.delta_k;
        self.has_ctx_data = m.has_data;
        self.model_short = m.model_short.clone();
        self.model_family = m.model_family.clone();
        self.tool_category = m.tool_category.clone();
        self.active_sessions = m.active_sessions;
        self.subagent_count = m.subagent_count;
        self.turn_tool_count = m.turn_tool_count;
        self.thinking_effort = m.thinking_effort.clone();
        self.live_status = m.live_status.clone();
        self.session_title = m.session_title.clone();
        self.total_prompt_k = m.total_prompt_tokens / 1000;
    }

    /// Updates visual activity/expression for live transcript stream without altering `posture`.
    pub fn mark_live_agy_state(&mut self, working: bool, is_error: bool, is_done: bool) {
        let now = Instant::now();
        self.last_activity = now;
        if self.posture == PetPosture::Dragged {
            return;
        }
        if is_error {
            self.activity = PetActivity::ErrorShock;
            self.expression = Expression::Surprised;
            self.activity_until = Some(now + Duration::from_secs(5));
        } else if is_done {
            self.turn_started_at = None;
            self.activity = PetActivity::Happy;
            self.expression = if self.cache_hit_pct >= 0.65 {
                Expression::Smug
            } else {
                Expression::WinkLaugh
            };
            self.activity_until = Some(now + Duration::from_secs(4));
        } else if working {
            let was_working = self.activity == PetActivity::Working;
            if self.turn_started_at.is_none() {
                self.turn_started_at = Some(now);
            }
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
        self.has_quota_data = q.available;
        self.quota_pct = if q.available { q.quota_pct } else { None };
        self.quota_reset = q.gemini_5h_reset.clone().unwrap_or_default();
        self.quota_weekly_pct = q.gemini_weekly;
        self.quota_mood = match self.quota_pct {
            None => "unknown".into(),
            Some(p) if p <= 0.005 => "empty".into(),
            Some(p) if p <= 0.12 => "critical".into(),
            Some(p) if p <= 0.30 => "low".into(),
            Some(_) => "ok".into(),
        };
        let reset_mins = parse_reset_minutes(&self.quota_reset);
        self.quota_reset_soon = matches!((self.quota_pct, reset_mins), (Some(p), Some(m)) if p <= 0.35 && m <= 30);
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
        if self.project_name.is_empty() {
            if let Some(proj) = infer_project_from_path(p) {
                self.project_name = proj;
            }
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
                if self.posture != PetPosture::Dragged {
                    let was_working = self.activity == PetActivity::Working;
                    if self.turn_started_at.is_none() {
                        self.turn_started_at = Some(now);
                    }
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
                self.turn_started_at = None;
                let is_err = payload
                    .termination_reason
                    .as_deref()
                    .map(|r| r == "ERROR")
                    .unwrap_or(false)
                    || payload
                        .error
                        .as_deref()
                        .map(|e| !e.trim().is_empty())
                        .unwrap_or(false);
                if self.posture != PetPosture::Dragged {
                    if is_err {
                        self.error_streak = self.error_streak.saturating_add(1);
                        self.activity = PetActivity::ErrorShock;
                        self.expression = Expression::Pout;
                    } else {
                        self.activity = PetActivity::Happy;
                        self.expression = if self.cache_hit_pct >= 0.65 {
                            Expression::Smug
                        } else {
                            Expression::WinkLaugh
                        };
                    }
                    self.activity_until = Some(now + Duration::from_secs(4));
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
        if let Some(until) = self.activity_until {
            if now >= until {
                self.activity_until = None;
                self.activity = PetActivity::Idle;
                self.expression = Expression::Smile;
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
        let idle = now.duration_since(self.last_activity).as_secs_f32();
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
        scalars.insert("last_command".into(), self.last_command.clone());
        scalars.insert("recent_error".into(), self.recent_error.clone());
        scalars.insert(
            "last_file".into(),
            self.touched_files.back().cloned().unwrap_or_default(),
        );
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
        scalars.insert("project_name".into(), self.project_name.clone());
        scalars.insert("thinking_effort".into(), self.thinking_effort.clone());
        scalars.insert("live_status".into(), self.live_status.clone());
        scalars.insert("quota_reset".into(), self.quota_reset.clone());
        scalars.insert("session_title".into(), self.session_title.clone());
        scalars.insert("active_step".into(), self.active_step.clone());
        scalars.insert("focus_summary".into(), self.focus_summary.clone());
        scalars.insert("tool_summary".into(), self.tool_summary.clone());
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
        numbers.insert("ctx_pct".into(), (self.ctx_pct * 100.0) as f64);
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

pub fn parse_reset_minutes(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if t == "即将刷新" || t.eq_ignore_ascii_case("soon") {
        return Some(0);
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
}
