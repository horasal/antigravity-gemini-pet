use crate::i18n::{Lang, format_live_status};
use chrono::{Local, TimeZone};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunPhase {
    #[default]
    Idle,
    Running,
    WaitingInput,
    Error,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LiveStatusKind {
    #[default]
    None,
    Thinking,
    WaitingInput,
    PlanExecuting,
    PlanReviewing,
    ToolReading(String),
    ToolWriting {
        write: bool,
        name: String,
    },
    ToolSearching,
    ToolRunning(String),
    ToolDelegating,
    ToolDrawing,
    Focus(String),
    StepProgress {
        done: usize,
        total: usize,
        title: String,
    },
    StepError,
    CommandError,
}

impl LiveStatusKind {
    fn can_replace_with_minor_tool(&self) -> bool {
        matches!(
            self,
            Self::None
                | Self::Thinking
                | Self::PlanExecuting
                | Self::PlanReviewing
                | Self::StepError
                | Self::CommandError
                | Self::ToolReading(_)
                | Self::ToolWriting { .. }
                | Self::ToolSearching
                | Self::ToolRunning(_)
                | Self::ToolDelegating
                | Self::ToolDrawing
        )
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::StepError | Self::CommandError)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptMetrics {
    pub has_data: bool,
    pub model: String,
    pub model_short: String,
    pub model_family: String,
    pub tool_category: String,
    pub turn_tool_count: u32,
    pub subagent_count: usize,
    pub thinking_effort: String,
    pub live_status: String,
    pub live_status_kind: LiveStatusKind,
    pub run_phase: RunPhase,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_prompt_tokens: u64,
    pub total_input_tokens: u64,
    pub output_tokens: u64,
    pub ctx_pct: f32,
    pub ctx_known: bool,
    pub cache_hit_pct: f32,
    pub delta_k: f32,
    pub context_window: Option<u64>,
    pub session_title: String,
    pub turn_count: u32,
    pub tool_calls_count: u32,
    pub total_output_tokens: u64,
    pub is_running: bool,
    pub active_sessions: usize,
    pub today_sessions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptEvent {
    SessionSwitched { title: String },
    TurnStarted,
    FocusUpdated { focus: String },
    ModelFamilyChanged { prev: String, next: String },
    ContextCompacted,
    SubagentLaunched {
        role: String,
        subagent_type: String,
        count: usize,
    },
    DrawingStarted,
    StepProgress {
        active_step: String,
        done: usize,
        total: usize,
    },
    ToolActivity {
        summary: String,
        tool_name: String,
        command: Option<String>,
        file_path: Option<String>,
    },
    FileTouched {
        tool_name: String,
        file_path: String,
    },
    WaitingUserInput,
    PlanTransition { entering_exec: bool },
    StepError { detail: String },
    StepSucceeded,
    TurnCompleted { tool_count: u32 },
    TurnErrored { detail: String },
    TurnCanceled,
}

/// Derives a session key matching HookPayload::effective_session_id() (conversation UUID)
/// from `.../<uuid>/.system_generated/logs/transcript.jsonl`, falling back to canonical path.
pub fn canonical_session_key_from_path(path: &Path) -> String {
    if path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) == Some("logs")
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some(".system_generated")
    {
        if let Some(uuid) = path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
        {
            return uuid.to_string();
        }
    }
    let norm = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    norm.to_string_lossy().to_ascii_lowercase()
}

pub fn normalize_session_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    #[cfg(windows)]
    {
        PathBuf::from(stripped.replace('/', "\\").to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(stripped)
    }
}

pub fn model_family(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("claude")
        || m.contains("anthropic")
        || m.contains("opus")
        || m.contains("sonnet")
        || m.contains("haiku")
    {
        "claude"
    } else if m.contains("gpt") || m.contains("openai") || m.contains("o3") || m.contains("o4") {
        "gpt"
    } else if m.contains("gemini")
        || m.contains("neon")
        || m.contains("hydrogen")
        || m.contains("carbon")
        || m.contains("argon")
        || m.contains("helium")
        || m.contains("flash")
    {
        "gemini"
    } else if m.trim().is_empty() {
        ""
    } else {
        "other"
    }
}

pub fn classify_tool_category(tool_name: &str, args: Option<&Value>) -> &'static str {
    let n = tool_name.to_ascii_lowercase();
    if n == "invoke_subagent" {
        if let Some(sub_val) = args.and_then(|a| a.get("Subagents").or_else(|| a.get("subagents"))) {
            let Some(arr) = unwrap_arg_json(sub_val).and_then(|v| v.as_array().cloned()) else {
                return "delegating";
            };
            if arr.is_empty() {
                return "";
            }
            let types: Vec<String> = arr
                .iter()
                .map(|item| {
                    item.get("TypeName")
                        .or_else(|| item.get("type_name"))
                        .and_then(unwrap_arg_str)
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                })
                .collect();
            if types.iter().all(|t| t.contains("image")) {
                return "drawing";
            }
            if types.iter().all(|t| t.contains("browser")) {
                return "searching";
            }
            return "delegating";
        }
        let tn = args
            .and_then(|a| {
                a.get("TypeName")
                    .or_else(|| a.get("type_name"))
                    .and_then(unwrap_arg_str)
            })
            .unwrap_or_default()
            .to_ascii_lowercase();
        if tn.contains("image") {
            return "drawing";
        }
        if tn.contains("browser") {
            return "searching";
        }
        return "delegating";
    }
    if n.contains("image") || n == "generate_image" {
        return "drawing";
    }
    if matches!(
        n.as_str(),
        "read_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "list_dir"
            | "find_by_name"
            | "grep_search"
            | "read_terminal"
    ) {
        return "reading";
    }
    if matches!(
        n.as_str(),
        "edit_file"
            | "write_file"
            | "write_to_file"
            | "replace_file_content"
            | "multi_replace_file_content"
    ) {
        return "writing";
    }
    if matches!(
        n.as_str(),
        "run_command" | "command_status" | "send_command_input"
    ) {
        return "running";
    }
    if matches!(
        n.as_str(),
        "search_web" | "read_url_content" | "search_marketplace" | "browser"
    ) {
        return "searching";
    }
    if matches!(n.as_str(), "swarm" | "run_workflow") {
        return "delegating";
    }
    if matches!(n.as_str(), "ask_question" | "notify_user") {
        return "asking";
    }
    ""
}

#[derive(Debug, Clone, Default)]
pub struct BrainScan {
    pub latest: Option<PathBuf>,
    pub all_entries: Vec<(SystemTime, PathBuf)>,
    pub active_sessions: usize,
    pub today_sessions: usize,
}

pub fn model_context_window(model: &str) -> Option<u64> {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") || m.contains("o3") || m.contains("o4") {
        Some(200_000)
    } else if m.contains("gpt-4o") {
        Some(128_000)
    } else if m.contains("gemini")
        || m.contains("neon")
        || m.contains("hydrogen")
        || m.contains("carbon")
        || m.contains("argon")
        || m.contains("helium")
        || m.contains("flash")
    {
        Some(1_000_000)
    } else {
        None
    }
}

pub fn shorten_model_name(model: &str) -> String {
    let m = model.to_ascii_lowercase();
    let fam = model_family(model);
    if m.contains("neon") {
        "Neon".into()
    } else if m.contains("hydrogen") {
        "Hydrogen".into()
    } else if m.contains("carbon") {
        "Carbon".into()
    } else if m.contains("argon") {
        "Argon".into()
    } else if m.contains("helium") {
        "Helium".into()
    } else if fam == "gemini" {
        if m.contains("flash-lite") {
            "Flash Lite".into()
        } else if m.contains("flash") {
            "Flash".into()
        } else if m.contains("pro") {
            "Gemini Pro".into()
        } else {
            trim_model_display(model)
        }
    } else if fam == "claude" {
        if m.contains("opus") {
            "Opus".into()
        } else if m.contains("sonnet") {
            "Sonnet".into()
        } else if m.contains("haiku") {
            "Haiku".into()
        } else {
            trim_model_display(model)
        }
    } else if fam == "gpt" {
        if m.contains("gpt-5-pro") || (m.contains("gpt-5") && m.contains("pro")) {
            "GPT-5 Pro".into()
        } else if m.contains("gpt-5") {
            "GPT-5".into()
        } else if m.contains("gpt-4o") {
            "GPT-4o".into()
        } else if m.contains("o3") {
            "o3".into()
        } else if m.contains("o4") {
            "o4".into()
        } else {
            trim_model_display(model)
        }
    } else if is_empty_or_trimmed_empty(model) {
        String::new()
    } else {
        trim_model_display(model)
    }
}

fn trim_model_display(model: &str) -> String {
    model
        .chars()
        .take(14)
        .collect::<String>()
        .trim_end_matches(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .to_string()
}

fn is_empty_or_trimmed_empty(s: &str) -> bool {
    s.trim().is_empty()
}

/// Maps model identifier or reasoning level into a concise thinking effort tier label.
pub fn extract_thinking_effort(model: &str) -> String {
    let m = model.trim().to_ascii_lowercase();
    if m.is_empty() {
        return String::new();
    }
    if matches!(m.as_str(), "xhigh" | "extra_high" | "extra-high")
        || m.contains("xhigh")
        || m.contains("extra_high")
        || m.contains("extra-high")
    {
        "极高".into()
    } else if m == "high"
        || m.ends_with("-high")
        || m.ends_with("_high")
        || m.contains("-high-")
        || m.contains("_high_")
    {
        "高".into()
    } else if matches!(m.as_str(), "medium" | "med")
        || m.contains("-medium")
        || m.contains("_medium")
        || m.contains("-med")
        || m.contains("_med")
    {
        "中".into()
    } else if m == "low"
        || m.ends_with("-low")
        || m.ends_with("_low")
        || m.contains("-low-")
        || m.contains("_low_")
    {
        "低".into()
    } else if matches!(m.as_str(), "minimal" | "none")
        || m.contains("minimal")
        || m.contains("-none")
        || m.contains("_none")
        || m.contains("flash-lite")
    {
        "极速".into()
    } else {
        String::new()
    }
}

/// Truncates text by approximate display width units (wide CJK glyphs = 2, ASCII = 1).
pub fn truncate_display_width(s: &str, max_units: usize) -> String {
    let trimmed = s.trim();
    if max_units == 0 {
        return String::new();
    }
    let total: usize = trimmed
        .chars()
        .map(|c| if c as u32 > 0x2E7F { 2 } else { 1 })
        .sum();
    if total <= max_units {
        return trimmed.to_string();
    }
    let limit = max_units.saturating_sub(2).max(2);
    let mut used = 0usize;
    let mut out = String::new();
    for ch in trimmed.chars() {
        let w = if ch as u32 > 0x2E7F { 2 } else { 1 };
        if used + w > limit {
            break;
        }
        used += w;
        out.push(ch);
    }
    format!("{out}…")
}

pub struct TranscriptTracker {
    path: Option<PathBuf>,
    cursor: u64,
    prev_total_tokens: u64,
    prefix_sig: Option<(u64, Vec<u8>)>,
    explicit_context_window: Option<u64>,
    pub metrics: TranscriptMetrics,
}

impl Default for TranscriptTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TranscriptTracker {
    pub fn new() -> Self {
        Self {
            path: None,
            cursor: 0,
            prev_total_tokens: 0,
            prefix_sig: None,
            explicit_context_window: None,
            metrics: TranscriptMetrics::default(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn clear_session(&mut self) {
        let active = self.metrics.active_sessions;
        let today = self.metrics.today_sessions;
        self.path = None;
        self.cursor = 0;
        self.prev_total_tokens = 0;
        self.prefix_sig = None;
        self.explicit_context_window = None;
        self.metrics = TranscriptMetrics {
            active_sessions: active,
            today_sessions: today,
            ..Default::default()
        };
    }

    fn reset_metrics_keeping_counts(&mut self) {
        let active = self.metrics.active_sessions;
        let today = self.metrics.today_sessions;
        self.cursor = 0;
        self.prev_total_tokens = 0;
        self.prefix_sig = None;
        self.explicit_context_window = None;
        self.metrics = TranscriptMetrics {
            active_sessions: active,
            today_sessions: today,
            ..Default::default()
        };
    }

    #[cfg(test)]
    pub fn set_path(&mut self, path: PathBuf) -> Option<TranscriptMetrics> {
        self.set_path_mode(path, false).0
    }

    pub fn set_path_mode(
        &mut self,
        path: PathBuf,
        emit_events: bool,
    ) -> (Option<TranscriptMetrics>, Vec<TranscriptEvent>) {
        if self.path.as_ref() == Some(&path) {
            return self.poll_incremental_inner(emit_events);
        }
        self.path = Some(path);
        self.reset_metrics_keeping_counts();
        self.poll_incremental_inner(emit_events)
    }

    pub fn apply_brain_scan(&mut self, scan: &BrainScan) {
        self.metrics.active_sessions = scan.active_sessions;
        self.metrics.today_sessions = scan.today_sessions;
    }

    /// Reads newly appended complete JSONL lines without emitting backlog notifications.
    #[cfg(test)]
    pub fn poll_incremental(&mut self) -> Option<TranscriptMetrics> {
        self.poll_incremental_inner(false).0
    }

    /// Reads newly appended complete JSONL lines and emits structured live telemetry events.
    #[cfg(test)]
    pub fn poll_incremental_events(&mut self) -> (Option<TranscriptMetrics>, Vec<TranscriptEvent>) {
        self.poll_incremental_inner(true)
    }

    fn set_live_status(&mut self, kind: LiveStatusKind) {
        self.metrics.live_status = format_live_status(&kind, Lang::Zh);
        self.metrics.live_status_kind = kind;
    }

    fn read_prefix_sig(path: &Path) -> Option<(u64, Vec<u8>)> {
        let mut f = File::open(path).ok()?;
        let mut head = [0u8; 64];
        let n = f.read(&mut head).ok()?;
        Some((n as u64, head[..n].to_vec()))
    }

    fn poll_incremental_inner(
        &mut self,
        emit_events: bool,
    ) -> (Option<TranscriptMetrics>, Vec<TranscriptEvent>) {
        let mut events = Vec::new();
        let Some(path) = self.path.clone() else {
            return (None, events);
        };
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if self.metrics.has_data || self.metrics.is_running || self.cursor > 0 {
                    self.clear_session();
                    return (Some(self.metrics.clone()), events);
                }
                return (None, events);
            }
            Err(_) => return (None, events),
        };
        let file_len = meta.len();
        let mut refreshed_sig: Option<(u64, Vec<u8>)> = None;
        let replaced = if self.cursor > 0 && file_len >= self.cursor {
            match (&self.prefix_sig, Self::read_prefix_sig(&path)) {
                (Some(prev), Some(curr)) => {
                    let check_len = prev.1.len().min(curr.1.len());
                    let differs = check_len == 0 || prev.1[..check_len] != curr.1[..check_len];
                    if !differs && curr.1.len() > prev.1.len() {
                        refreshed_sig = Some(curr);
                    }
                    differs
                }
                _ => false,
            }
        } else {
            false
        };
        if let Some(sig) = refreshed_sig {
            self.prefix_sig = Some(sig);
        }
        let was_reset = file_len < self.cursor || replaced;
        if was_reset {
            self.reset_metrics_keeping_counts();
        }
        if file_len == self.cursor {
            return (was_reset.then(|| self.metrics.clone()), events);
        }

        let Ok(mut file) = File::open(&path) else {
            return (None, events);
        };
        if file.seek(SeekFrom::Start(self.cursor)).is_err() {
            return (None, events);
        }
        let mut buf = Vec::new();
        if file.read_to_end(&mut buf).is_err() {
            return (None, events);
        }

        let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
            return (was_reset.then(|| self.metrics.clone()), events);
        };
        if self.prefix_sig.is_none() && self.cursor == 0 {
            let n = buf.len().min(64);
            self.prefix_sig = Some((n as u64, buf[..n].to_vec()));
        }
        let slice = &buf[..=last_nl];
        self.cursor += (last_nl + 1) as u64;

        let text = String::from_utf8_lossy(slice);
        let mut updated = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                let changed = self.apply_json_line(
                    &val,
                    if emit_events { Some(&mut events) } else { None },
                );
                if changed {
                    updated = true;
                }
            }
        }

        ((updated || was_reset).then(|| self.metrics.clone()), events)
    }

    fn apply_json_line(
        &mut self,
        v: &Value,
        mut events: Option<&mut Vec<TranscriptEvent>>,
    ) -> bool {
        let mut updated = false;
        let line_type = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
        let status = v.get("status").and_then(|s| s.as_str()).unwrap_or("");

        if let Some(m) = v
            .get("model")
            .or_else(|| v.get("modelName"))
            .and_then(|s| s.as_str())
        {
            let model_changed = m != self.metrics.model;
            let prev_fam = self.metrics.model_family.clone();
            let next_fam = model_family(m).to_string();
            self.metrics.model = m.to_string();
            self.metrics.model_short = shorten_model_name(m);
            if !next_fam.is_empty() && next_fam != prev_fam {
                self.metrics.model_family = next_fam.clone();
                if !prev_fam.is_empty() {
                    if let Some(ev) = events.as_deref_mut() {
                        ev.push(TranscriptEvent::ModelFamilyChanged {
                            prev: prev_fam,
                            next: next_fam,
                        });
                    }
                }
            }
            let eff = extract_thinking_effort(m);
            if model_changed {
                self.metrics.thinking_effort = eff;
                self.explicit_context_window = None;
                let inferred = model_context_window(m);
                self.metrics.context_window = inferred;
                self.metrics.ctx_known = inferred.is_some();
                self.metrics.ctx_pct = match inferred {
                    Some(w) if self.metrics.total_prompt_tokens > 0 => {
                        (self.metrics.total_prompt_tokens as f32 / w as f32).clamp(0.0, 1.0)
                    }
                    _ => 0.0,
                };
            } else if !eff.is_empty() {
                self.metrics.thinking_effort = eff;
            }
            updated = true;
        }
        if let Some(level) = v
            .get("thinking_level")
            .or_else(|| v.get("reasoning_effort"))
            .or_else(|| v.get("thinking_effort"))
            .or_else(|| v.get("thinkingLevel"))
            .or_else(|| v.get("reasoningEffort"))
            .or_else(|| v.get("thinkingEffort"))
            .and_then(|s| s.as_str())
        {
            let norm = level.trim().to_ascii_lowercase();
            if norm.is_empty() || norm == "auto" {
                if !self.metrics.thinking_effort.is_empty() {
                    self.metrics.thinking_effort.clear();
                    updated = true;
                }
            } else {
                let eff = extract_thinking_effort(level);
                if !eff.is_empty() {
                    self.metrics.thinking_effort = eff;
                    updated = true;
                }
            }
        }

        if line_type == "USER_INPUT" {
            self.metrics.turn_count = self.metrics.turn_count.saturating_add(1);
            self.metrics.turn_tool_count = 0;
            self.metrics.subagent_count = 0;
            let mut compacted_only = false;
            if let Some(content) = v.get("content").and_then(|s| s.as_str()) {
                compacted_only =
                    content.contains("<CONTEXT_SUMMARY>") && !content.contains("<USER_REQUEST>");
                if compacted_only {
                    self.metrics.tool_category = "compacting".into();
                    if let Some(ev) = events.as_deref_mut() {
                        ev.push(TranscriptEvent::ContextCompacted);
                    }
                }
                if !compacted_only || self.metrics.session_title.is_empty() {
                    let title = summarize_session_title(content);
                    if !title.is_empty() {
                        self.metrics.session_title = title;
                    }
                }
            }
            self.metrics.is_running = true;
            self.metrics.run_phase = RunPhase::Running;
            self.set_live_status(LiveStatusKind::Thinking);
            if !compacted_only {
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::TurnStarted);
                }
            }
            updated = true;
        }

        let tool_calls = v.get("tool_calls").and_then(|t| t.as_array());
        if let Some(tcs) = tool_calls {
            if !tcs.is_empty() {
                self.metrics.tool_calls_count =
                    self.metrics.tool_calls_count.saturating_add(tcs.len() as u32);
                self.metrics.turn_tool_count =
                    self.metrics.turn_tool_count.saturating_add(tcs.len() as u32);
                self.metrics.is_running = true;
                if self.metrics.run_phase != RunPhase::WaitingInput {
                    self.metrics.run_phase = RunPhase::Running;
                }
                for tc in tcs {
                    self.ingest_tool_call_activity(tc, events.as_deref_mut());
                }
                updated = true;
            }
        }

        if line_type == "GENERIC" {
            let content = v.get("content").and_then(|s| s.as_str()).unwrap_or("");
            if status == "ERROR" {
                self.set_live_status(LiveStatusKind::StepError);
                self.metrics.run_phase = RunPhase::Error;
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::StepError {
                        detail: first_non_empty_line(content),
                    });
                }
                updated = true;
            } else if status == "DONE" {
                if let Some(err_detail) = detect_command_failure(content) {
                    self.set_live_status(LiveStatusKind::CommandError);
                    self.metrics.run_phase = RunPhase::Error;
                    if let Some(ev) = events.as_deref_mut() {
                        ev.push(TranscriptEvent::StepError { detail: err_detail });
                    }
                    updated = true;
                } else {
                    if self.metrics.is_running {
                        if self.metrics.live_status_kind.is_error()
                            || self.metrics.live_status_kind == LiveStatusKind::WaitingInput
                        {
                            self.set_live_status(LiveStatusKind::Thinking);
                        }
                        if matches!(self.metrics.run_phase, RunPhase::Error | RunPhase::WaitingInput) {
                            self.metrics.run_phase = RunPhase::Running;
                        }
                        if let Some(ev) = events.as_deref_mut() {
                            ev.push(TranscriptEvent::StepSucceeded);
                        }
                        updated = true;
                    }
                }
            }
        }

        if line_type == "PLANNER_RESPONSE" {
            let no_tools = tool_calls.map(|t| t.is_empty()).unwrap_or(true);
            if status == "RUNNING" {
                let mut changed = false;
                if !self.metrics.is_running {
                    self.metrics.is_running = true;
                    changed = true;
                }
                if self.metrics.run_phase != RunPhase::WaitingInput
                    && self.metrics.run_phase != RunPhase::Running
                {
                    self.metrics.run_phase = RunPhase::Running;
                    changed = true;
                }
                if changed {
                    updated = true;
                }
            } else if status == "DONE" && no_tools {
                let tool_count = self.metrics.turn_tool_count;
                self.metrics.is_running = false;
                self.metrics.run_phase = RunPhase::Idle;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.set_live_status(LiveStatusKind::None);
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::TurnCompleted { tool_count });
                }
                updated = true;
            } else if matches!(status, "ERROR" | "FAILED") {
                self.metrics.is_running = false;
                self.metrics.run_phase = RunPhase::Error;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.set_live_status(LiveStatusKind::StepError);
                if let Some(ev) = events.as_deref_mut() {
                    let detail = v
                        .get("content")
                        .and_then(|s| s.as_str())
                        .map(first_non_empty_line)
                        .unwrap_or_default();
                    ev.push(TranscriptEvent::TurnErrored { detail });
                }
                updated = true;
            } else if matches!(status, "CANCELED" | "CANCELLED" | "ABORTED") {
                self.metrics.is_running = false;
                self.metrics.run_phase = RunPhase::Canceled;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.set_live_status(LiveStatusKind::None);
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::TurnCanceled);
                }
                updated = true;
            }
        } else if !status.is_empty() && line_type != "USER_INPUT" {
            if status == "RUNNING" && !self.metrics.is_running {
                self.metrics.is_running = true;
                if self.metrics.run_phase != RunPhase::WaitingInput {
                    self.metrics.run_phase = RunPhase::Running;
                }
                updated = true;
            } else if status == "FAILED" && self.metrics.is_running {
                self.metrics.is_running = false;
                self.metrics.run_phase = RunPhase::Error;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.set_live_status(LiveStatusKind::StepError);
                if let Some(ev) = events.as_deref_mut() {
                    let detail = v
                        .get("content")
                        .and_then(|s| s.as_str())
                        .map(first_non_empty_line)
                        .unwrap_or_default();
                    ev.push(TranscriptEvent::TurnErrored { detail });
                }
                updated = true;
            } else if matches!(status, "CANCELED" | "CANCELLED" | "ABORTED")
                && self.metrics.is_running
            {
                self.metrics.is_running = false;
                self.metrics.run_phase = RunPhase::Canceled;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.set_live_status(LiveStatusKind::None);
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::TurnCanceled);
                }
                updated = true;
            }
        }

        let usage = v.get("usage").unwrap_or(v);
        let input = usage
            .get("input_tokens")
            .or_else(|| usage.get("inputTokens"))
            .or_else(|| v.get("input_tokens"))
            .and_then(|n| n.as_u64());
        let cache = usage
            .get("cache_read_tokens")
            .or_else(|| usage.get("cacheReadTokens"))
            .or_else(|| usage.get("cache_read_input_tokens"))
            .or_else(|| v.get("cache_read_tokens"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0);
        let output = usage
            .get("output_tokens")
            .or_else(|| usage.get("outputTokens"))
            .or_else(|| v.get("output_tokens"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0);

        let explicit_window = usage
            .get("context_window")
            .or_else(|| usage.get("max_context_tokens"))
            .or_else(|| v.get("context_window"))
            .or_else(|| v.get("contextWindow"))
            .and_then(|n| n.as_u64())
            .filter(|&w| w > 0);

        let Some(input_tokens) = input else {
            if let Some(w) = explicit_window {
                self.explicit_context_window = Some(w);
                self.metrics.context_window = Some(w);
                self.metrics.ctx_known = true;
                if self.metrics.total_prompt_tokens > 0 {
                    self.metrics.ctx_pct =
                        (self.metrics.total_prompt_tokens as f32 / w as f32).clamp(0.0, 1.0);
                }
                updated = true;
            }
            return updated;
        };

        if let Some(w) = explicit_window {
            self.explicit_context_window = Some(w);
        }
        let window = explicit_window
            .or(self.explicit_context_window)
            .or_else(|| model_context_window(&self.metrics.model));

        // Antigravity transcript logs uncached `input_tokens` + `cache_read_tokens` separately,
        // so total prompt context is their sum.
        let total_prompt = input_tokens.saturating_add(cache);
        let total_all = total_prompt.saturating_add(output);
        let delta = total_all.saturating_sub(self.prev_total_tokens);
        self.prev_total_tokens = total_all;

        self.metrics.has_data = total_prompt > 0;
        self.metrics.input_tokens = input_tokens;
        self.metrics.cache_read_tokens = cache;
        self.metrics.total_prompt_tokens = total_prompt;
        self.metrics.total_input_tokens = self.metrics.total_input_tokens.saturating_add(input_tokens);
        self.metrics.output_tokens = output;
        self.metrics.total_output_tokens = self.metrics.total_output_tokens.saturating_add(output);
        self.metrics.context_window = window;
        if let Some(w) = window {
            self.metrics.ctx_known = true;
            self.metrics.ctx_pct = (total_prompt as f32 / w as f32).clamp(0.0, 1.0);
        } else {
            self.metrics.ctx_known = false;
            self.metrics.ctx_pct = 0.0;
        }
        self.metrics.cache_hit_pct = if total_prompt > 0 {
            (cache as f32 / total_prompt as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.metrics.delta_k = delta as f32 / 1000.0;
        true
    }

    fn ingest_tool_call_activity(
        &mut self,
        tc: &Value,
        mut events: Option<&mut Vec<TranscriptEvent>>,
    ) {
        let name = tc.get("name").and_then(|s| s.as_str()).unwrap_or("");
        let args = tc.get("args");
        let cat = classify_tool_category(name, args);
        if !cat.is_empty() {
            self.metrics.tool_category = cat.to_string();
        }
        match name {
            "update_focus" => {
                if let Some(focus) = args.and_then(|a| a.get("focus")).and_then(unwrap_arg_str) {
                    if !focus.is_empty() {
                        self.set_live_status(LiveStatusKind::Focus(focus.clone()));
                        if let Some(ev) = events.as_deref_mut() {
                            ev.push(TranscriptEvent::FocusUpdated { focus });
                        }
                    }
                }
            }
            "update_steps" => {
                if let Some(Value::Array(items)) =
                    args.and_then(|a| a.get("steps")).and_then(unwrap_arg_json)
                {
                    let total = items.len();
                    let done = items
                        .iter()
                        .filter(|s| s.get("status").and_then(|v| v.as_str()) == Some("done"))
                        .count();
                    let active_step = items
                        .iter()
                        .find(|s| s.get("status").and_then(|v| v.as_str()) == Some("in_progress"))
                        .or_else(|| {
                            items
                                .iter()
                                .rev()
                                .find(|s| s.get("status").and_then(|v| v.as_str()) == Some("done"))
                        })
                        .and_then(|s| s.get("title").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if total > 0 {
                        self.set_live_status(LiveStatusKind::StepProgress {
                            done,
                            total,
                            title: active_step.clone(),
                        });
                        if let Some(ev) = events.as_deref_mut() {
                            ev.push(TranscriptEvent::StepProgress {
                                active_step,
                                done,
                                total,
                            });
                        }
                    }
                }
            }
            "ask_question" => {
                self.metrics.run_phase = RunPhase::WaitingInput;
                self.set_live_status(LiveStatusKind::WaitingInput);
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::WaitingUserInput);
                }
            }
            "exit_plan_mode" | "enter_plan_mode" => {
                let entering_exec = name == "exit_plan_mode";
                self.set_live_status(if entering_exec {
                    LiveStatusKind::PlanExecuting
                } else {
                    LiveStatusKind::PlanReviewing
                });
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::PlanTransition { entering_exec });
                }
            }
            "run_command" => {
                let command = args
                    .and_then(|a| a.get("CommandLine").or_else(|| a.get("command")))
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty());
                // Never fall back to raw CommandLine for display/dialogue summary to avoid leaking secrets.
                let summary = args
                    .and_then(|a| a.get("toolSummary"))
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "运行命令".into());
                self.set_live_status(LiveStatusKind::ToolRunning(summary.clone()));
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::ToolActivity {
                        summary,
                        tool_name: name.to_string(),
                        command,
                        file_path: None,
                    });
                }
            }
            "edit_file"
            | "write_file"
            | "write_to_file"
            | "replace_file_content"
            | "multi_replace_file_content" => {
                let is_write = matches!(name, "write_file" | "write_to_file");
                let verb = if is_write { "写入" } else { "修改" };
                let full_path = args
                    .and_then(|a| {
                        a.get("Path")
                            .or_else(|| a.get("TargetFile"))
                            .or_else(|| a.get("path"))
                    })
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty());
                let base = full_path
                    .as_deref()
                    .and_then(|p| {
                        Path::new(p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                let summary = if base.is_empty() {
                    format!("{verb}文件")
                } else {
                    format!("{verb} {base}")
                };
                if self.metrics.live_status_kind.can_replace_with_minor_tool() {
                    self.set_live_status(LiveStatusKind::ToolWriting {
                        write: is_write,
                        name: base,
                    });
                }
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::ToolActivity {
                        summary,
                        tool_name: name.to_string(),
                        command: None,
                        file_path: full_path,
                    });
                }
            }
            "invoke_subagent" => {
                // Handle both singular Role/TypeName and official Hook-style Subagents[] (raw array OR JSON-encoded string).
                let parsed_subs = args
                    .and_then(|a| a.get("Subagents").or_else(|| a.get("subagents")))
                    .and_then(unwrap_arg_json)
                    .and_then(|v| v.as_array().cloned());
                if let Some(subs) = parsed_subs {
                    if subs.is_empty() {
                        return;
                    }
                    let type_of = |s: &Value| {
                        s.get("TypeName")
                            .or_else(|| s.get("type_name"))
                            .and_then(unwrap_arg_str)
                            .unwrap_or_default()
                    };
                    let role_of = |s: &Value| {
                        s.get("Role")
                            .or_else(|| s.get("role"))
                            .and_then(unwrap_arg_str)
                            .filter(|r| !r.is_empty())
                            .unwrap_or_else(|| "子任务协作".into())
                    };
                    let type_is_image = |s: &Value| type_of(s).to_ascii_lowercase().contains("image");
                    let non_img: Vec<&Value> = subs.iter().filter(|s| !type_is_image(s)).collect();
                    let has_img = subs.iter().any(type_is_image);
                    if !non_img.is_empty() {
                        self.metrics.subagent_count =
                            self.metrics.subagent_count.saturating_add(non_img.len());
                    }
                    self.set_live_status(if has_img && non_img.is_empty() {
                        LiveStatusKind::ToolDrawing
                    } else {
                        LiveStatusKind::ToolDelegating
                    });
                    let summary_role = non_img
                        .first()
                        .copied()
                        .or_else(|| subs.first())
                        .map(role_of)
                        .unwrap_or_else(|| "子任务协作".into());
                    if let Some(ev) = events.as_deref_mut() {
                        if has_img {
                            ev.push(TranscriptEvent::DrawingStarted);
                        }
                        if let Some(first_non_img) = non_img.first() {
                            ev.push(TranscriptEvent::SubagentLaunched {
                                role: role_of(first_non_img),
                                subagent_type: type_of(first_non_img),
                                count: self.metrics.subagent_count,
                            });
                        }
                        ev.push(TranscriptEvent::ToolActivity {
                            summary: summary_role,
                            tool_name: name.to_string(),
                            command: None,
                            file_path: None,
                        });
                    }
                } else {
                    let role = args
                        .and_then(|a| a.get("Role").or_else(|| a.get("role")))
                        .and_then(unwrap_arg_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "子任务协作".into());
                    let subagent_type = args
                        .and_then(|a| a.get("TypeName").or_else(|| a.get("type_name")))
                        .and_then(unwrap_arg_str)
                        .unwrap_or_default();
                    let is_img = subagent_type.to_ascii_lowercase().contains("image");
                    if !is_img {
                        self.metrics.subagent_count = self.metrics.subagent_count.saturating_add(1);
                    }
                    self.set_live_status(if is_img {
                        LiveStatusKind::ToolDrawing
                    } else {
                        LiveStatusKind::ToolDelegating
                    });
                    if let Some(ev) = events.as_deref_mut() {
                        if is_img {
                            ev.push(TranscriptEvent::DrawingStarted);
                        } else {
                            ev.push(TranscriptEvent::SubagentLaunched {
                                role: role.clone(),
                                subagent_type,
                                count: self.metrics.subagent_count,
                            });
                        }
                        ev.push(TranscriptEvent::ToolActivity {
                            summary: role,
                            tool_name: name.to_string(),
                            command: None,
                            file_path: None,
                        });
                    }
                }
            }
            "read_file" | "view_file" | "grep_search" | "find_by_name" | "search_web" => {
                let is_read = matches!(name, "read_file" | "view_file" | "grep_search" | "find_by_name");
                let mut touched_path = None;
                if is_read {
                    if let Some(fp) = args
                        .and_then(|a| {
                            a.get("Path")
                                .or_else(|| a.get("AbsolutePath"))
                                .or_else(|| a.get("path"))
                        })
                        .and_then(unwrap_arg_str)
                        .filter(|s| !s.is_empty())
                    {
                        touched_path = Some(fp.clone());
                        if let Some(ev) = events.as_deref_mut() {
                            ev.push(TranscriptEvent::FileTouched {
                                tool_name: name.to_string(),
                                file_path: fp,
                            });
                        }
                    }
                }
                let base_name = touched_path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                    .unwrap_or("")
                    .to_string();
                let summary = if is_read {
                    if !base_name.is_empty() {
                        format!("阅读 {base_name}")
                    } else {
                        "阅读源码中".into()
                    }
                } else {
                    "检索资料中".into()
                };
                if self.metrics.live_status_kind.can_replace_with_minor_tool() {
                    if is_read {
                        self.set_live_status(LiveStatusKind::ToolReading(base_name));
                    } else {
                        self.set_live_status(LiveStatusKind::ToolSearching);
                    }
                }
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::ToolActivity {
                        summary,
                        tool_name: name.to_string(),
                        command: None,
                        file_path: touched_path,
                    });
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionPollUpdate {
    pub active_path: Option<PathBuf>,
    pub switched: bool,
    pub metrics: TranscriptMetrics,
    pub events: Vec<TranscriptEvent>,
}

/// Multi-session registry retaining per-file read cursors so switching or newly discovered
/// short turns never drop terminal events or leak stale metrics across conversations.
pub struct SessionRegistry {
    trackers: HashMap<PathBuf, TranscriptTracker>,
    known_at_startup: HashSet<PathBuf>,
    deferred_events: HashMap<PathBuf, (std::time::Instant, Vec<TranscriptEvent>)>,
    active_path: Option<PathBuf>,
    active_key: Option<PathBuf>,
}

impl Default for SessionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self {
            trackers: HashMap::new(),
            known_at_startup: HashSet::new(),
            deferred_events: HashMap::new(),
            active_path: None,
            active_key: None,
        }
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active_path.as_deref()
    }

    pub fn seed_startup(&mut self, scan: &BrainScan, now: SystemTime) -> Option<SessionPollUpdate> {
        for (modified, path) in &scan.all_entries {
            let key = normalize_session_path(path);
            let mut tr = TranscriptTracker::new();
            tr.apply_brain_scan(scan);
            let _ = tr.set_path_mode(path.clone(), false);
            let stale = now
                .duration_since(*modified)
                .map(|d| d > Duration::from_secs(300))
                .unwrap_or(false);
            if stale {
                tr.metrics.is_running = false;
                tr.metrics.run_phase = RunPhase::Idle;
                tr.set_live_status(LiveStatusKind::None);
            }
            self.known_at_startup.insert(key.clone());
            self.trackers.insert(key, tr);
        }
        self.active_path = scan.latest.clone();
        self.active_key = self.active_path.as_deref().map(normalize_session_path);
        self.active_key.as_ref().and_then(|k| {
            self.trackers.get(k).map(|tr| SessionPollUpdate {
                active_path: tr.path().map(Path::to_path_buf),
                switched: true,
                metrics: tr.metrics.clone(),
                events: Vec::new(),
            })
        })
    }

    pub fn poll_update(
        &mut self,
        scan: &BrainScan,
        hook_hint_path: Option<&Path>,
        emit_events: bool,
    ) -> Option<SessionPollUpdate> {
        let mut switched = false;
        let mut pending_events: Vec<TranscriptEvent> = Vec::new();
        let mut per_path_events: HashMap<PathBuf, Vec<TranscriptEvent>> = HashMap::new();
        let mut polled_keys: HashSet<PathBuf> = HashSet::new();
        let mut metrics_changed = false;
        let now_inst = std::time::Instant::now();

        // Prune deleted paths and expired deferred events so stale trackers never accumulate.
        self.trackers
            .retain(|_, tr| tr.path().is_some_and(Path::exists));
        self.known_at_startup.retain(|p| p.exists());
        self.deferred_events
            .retain(|p, (ts, _)| p.exists() && now_inst.duration_since(*ts) <= Duration::from_secs(15));

        // Track if any non-active session (new or already tracked) started a turn or awaits input.
        let mut started_session: Option<PathBuf> = None;

        if emit_events && hook_hint_path.is_none() {
            let mut sorted_entries: Vec<&(SystemTime, PathBuf)> =
                scan.all_entries.iter().collect();
            sorted_entries.sort_by(|a, b| b.0.cmp(&a.0));
            for (_modified, path) in sorted_entries.into_iter().take(12) {
                let key = normalize_session_path(path);
                if !self.trackers.contains_key(&key) {
                    let mut tr = TranscriptTracker::new();
                    tr.apply_brain_scan(scan);
                    let is_startup_old = self.known_at_startup.contains(&key);
                    let (_, evs) = tr.set_path_mode(path.clone(), emit_events && !is_startup_old);
                    if started_session.is_none()
                        && evs.iter().any(|e| {
                            matches!(
                                e,
                                TranscriptEvent::TurnStarted | TranscriptEvent::WaitingUserInput
                            )
                        })
                    {
                        started_session = Some(path.clone());
                    }
                    if !evs.is_empty() {
                        per_path_events.insert(key.clone(), evs);
                    }
                    polled_keys.insert(key.clone());
                    self.trackers.insert(key, tr);
                } else if self.active_key.as_ref() != Some(&key) {
                    if let Some(tr) = self.trackers.get_mut(&key) {
                        let (_, evs) = tr.poll_incremental_inner(emit_events);
                        if started_session.is_none()
                            && evs.iter().any(|e| {
                                matches!(
                                    e,
                                    TranscriptEvent::TurnStarted | TranscriptEvent::WaitingUserInput
                                )
                            })
                        {
                            started_session = Some(path.clone());
                        }
                        if !evs.is_empty() {
                            per_path_events.insert(key.clone(), evs);
                        }
                        polled_keys.insert(key);
                    }
                }
            }
        }

        // Determine active path with switch hysteresis.
        let desired = if let Some(hint) = hook_hint_path {
            if hint.exists() {
                Some(hint.to_path_buf())
            } else {
                scan.latest.clone().filter(|p| p.exists())
            }
        } else if let (Some(curr), Some(curr_key)) =
            (self.active_path.as_ref(), self.active_key.as_ref())
        {
            let curr_exists = curr.exists();
            if !curr_exists {
                scan.latest.clone().filter(|p| p.exists())
            } else if let Some(new_turn_path) = started_session {
                Some(new_turn_path)
            } else {
                let curr_running = self
                    .trackers
                    .get(curr_key)
                    .map(|t| t.metrics.is_running || t.metrics.run_phase == RunPhase::WaitingInput)
                    .unwrap_or(false);
                if curr_running {
                    Some(curr.clone())
                } else {
                    scan.latest.clone().filter(|p| p.exists())
                }
            }
        } else {
            scan.latest.clone().filter(|p| p.exists())
        };
        let desired_key = desired.as_deref().map(normalize_session_path);

        if desired_key != self.active_key {
            self.active_path = desired;
            self.active_key = desired_key;
            switched = true;
            metrics_changed = true;
            if let (Some(p), Some(pk)) = (self.active_path.clone(), self.active_key.clone()) {
                if !self.trackers.contains_key(&pk) {
                    let mut tr = TranscriptTracker::new();
                    tr.apply_brain_scan(scan);
                    let is_startup_old = self.known_at_startup.contains(&pk);
                    let (_, evs) = tr.set_path_mode(p, emit_events && !is_startup_old);
                    if !evs.is_empty() {
                        per_path_events.insert(pk.clone(), evs);
                    }
                    polled_keys.insert(pk.clone());
                    self.trackers.insert(pk, tr);
                }
            }
        } else if self.active_path.is_none() && desired.is_some() {
            self.active_path = desired;
        }

        let (Some(active), Some(active_key)) = (self.active_path.clone(), self.active_key.clone())
        else {
            // Buffer critical events from background sessions before returning None.
            for (k, evs) in per_path_events {
                let crit: Vec<TranscriptEvent> = evs
                    .into_iter()
                    .filter(|e| {
                        matches!(
                            e,
                            TranscriptEvent::WaitingUserInput
                                | TranscriptEvent::TurnCompleted { .. }
                                | TranscriptEvent::TurnErrored { .. }
                                | TranscriptEvent::TurnCanceled
                        )
                    })
                    .collect();
                if !crit.is_empty() {
                    self.deferred_events
                        .entry(k)
                        .and_modify(|(_, buf)| {
                            buf.extend(crit.clone());
                            if buf.len() > 8 {
                                let drop_n = buf.len() - 8;
                                buf.drain(..drop_n);
                            }
                        })
                        .or_insert((now_inst, crit));
                }
            }
            if switched {
                return Some(SessionPollUpdate {
                    active_path: None,
                    switched: true,
                    metrics: TranscriptMetrics {
                        active_sessions: scan.active_sessions,
                        today_sessions: scan.today_sessions,
                        ..Default::default()
                    },
                    events: Vec::new(),
                });
            }
            return None;
        };

        let needs_init = self
            .trackers
            .get(&active_key)
            .is_none_or(|t| t.path().is_none());
        if needs_init {
            let mut tr = TranscriptTracker::new();
            tr.apply_brain_scan(scan);
            let is_startup_old = self.known_at_startup.contains(&active_key);
            let (_, evs) = tr.set_path_mode(active.clone(), emit_events && !is_startup_old);
            if !evs.is_empty() {
                per_path_events
                    .entry(active_key.clone())
                    .or_default()
                    .extend(evs);
            }
            polled_keys.insert(active_key.clone());
            self.trackers.insert(active_key.clone(), tr);
            metrics_changed = true;
        }

        let tr = self
            .trackers
            .get_mut(&active_key)
            .expect("active tracker initialized above");
        let prev_active = tr.metrics.active_sessions;
        let prev_today = tr.metrics.today_sessions;
        tr.apply_brain_scan(scan);
        if prev_active != scan.active_sessions || prev_today != scan.today_sessions {
            metrics_changed = true;
        }
        if emit_events {
            if let Some((_, def_evs)) = self.deferred_events.remove(&active_key) {
                pending_events.extend(def_evs);
                metrics_changed = true;
            }
        }
        if let Some(evs) = per_path_events.remove(&active_key) {
            pending_events.extend(coalesce_burst_events(evs));
            metrics_changed = true;
        }
        if !polled_keys.contains(&active_key) {
            let (m_opt, evs) = tr.poll_incremental_inner(emit_events);
            if m_opt.is_some() {
                metrics_changed = true;
            }
            if !evs.is_empty() {
                pending_events.extend(coalesce_burst_events(evs));
            }
        }

        // Preserve critical events for non-active sessions instead of discarding them.
        for (k, evs) in per_path_events {
            let crit: Vec<TranscriptEvent> = evs
                .into_iter()
                .filter(|e| {
                    matches!(
                        e,
                        TranscriptEvent::WaitingUserInput
                            | TranscriptEvent::TurnCompleted { .. }
                            | TranscriptEvent::TurnErrored { .. }
                            | TranscriptEvent::TurnCanceled
                    )
                })
                .collect();
            if !crit.is_empty() {
                self.deferred_events
                    .entry(k)
                    .and_modify(|(_, buf)| {
                        buf.extend(crit.clone());
                        if buf.len() > 8 {
                            let drop_n = buf.len() - 8;
                            buf.drain(..drop_n);
                        }
                    })
                    .or_insert((now_inst, crit));
            }
        }

        if switched {
            let title = tr.metrics.session_title.clone();
            pending_events.insert(0, TranscriptEvent::SessionSwitched { title });
        }

        if !switched && !metrics_changed && pending_events.is_empty() {
            return None;
        }

        Some(SessionPollUpdate {
            active_path: tr.path().map(Path::to_path_buf),
            switched,
            metrics: tr.metrics.clone(),
            events: pending_events,
        })
    }
}

fn coalesce_burst_events(events: Vec<TranscriptEvent>) -> Vec<TranscriptEvent> {
    if events.len() <= 4 {
        return events;
    }
    let mut kept = Vec::new();
    let mut last_tool: Option<TranscriptEvent> = None;
    let mut last_file: Option<TranscriptEvent> = None;
    for ev in events {
        match ev {
            TranscriptEvent::ToolActivity { .. } => last_tool = Some(ev),
            TranscriptEvent::FileTouched { .. } => last_file = Some(ev),
            other => kept.push(other),
        }
    }
    if let Some(f) = last_file {
        kept.push(f);
    }
    if let Some(t) = last_tool {
        kept.push(t);
    }
    kept
}

fn first_non_empty_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .take(64)
        .collect()
}

fn detect_command_failure(content: &str) -> Option<String> {
    let first = content.lines().map(str::trim).find(|l| !l.is_empty())?;
    let rest = first.strip_prefix("Command exited with code ")?;
    let code_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let code: i32 = code_str.parse().ok()?;
    if code != 0 {
        Some(first.chars().take(64).collect())
    } else {
        None
    }
}

fn unwrap_arg_str(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
                if let Ok(inner) = serde_json::from_str::<String>(trimmed) {
                    return Some(inner.trim().to_string());
                }
            }
            Some(trimmed.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn unwrap_arg_json(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => serde_json::from_str::<Value>(s.trim()).ok(),
        Value::Array(_) | Value::Object(_) => Some(v.clone()),
        _ => None,
    }
}

fn summarize_session_title(raw: &str) -> String {
    let body = if let Some(start) = raw.find("<USER_REQUEST>") {
        let rest = &raw[start + "<USER_REQUEST>".len()..];
        if let Some(end) = rest.find("</USER_REQUEST>") {
            &rest[..end]
        } else {
            rest
        }
    } else {
        raw
    };

    let line = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('<'))
        .unwrap_or("")
        .trim_matches(|c: char| matches!(c, '：' | ':' | '。' | '.' | '`' | '"' | '\''));

    truncate_display_width(line, 16)
}

pub fn scan_brain_sessions() -> BrainScan {
    let Some(home) = dirs::home_dir() else {
        return BrainScan::default();
    };
    let roots = [
        home.join(".gemini").join("antigravity").join("brain"),
        home.join(".gemini").join("antigravity-ide").join("brain"),
        home.join(".gemini").join("antigravity-cli").join("brain"),
    ];

    let now = SystemTime::now();
    let today_start = Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|dt| SystemTime::from(dt.to_utc()));
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    let mut all_entries: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut active_sessions = 0usize;
    let mut today_sessions = 0usize;

    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry
                .path()
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if let Ok(meta) = fs::metadata(&candidate) {
                if meta.len() == 0 {
                    continue;
                }
                if let Ok(modified) = meta.modified() {
                    if let Ok(age) = now.duration_since(modified) {
                        if age.as_secs() <= 600 {
                            active_sessions += 1;
                        }
                    }
                    if today_start
                        .map(|start| modified >= start)
                        .unwrap_or_else(|| now.duration_since(modified).map(|a| a.as_secs() <= 86_400).unwrap_or(false))
                    {
                        today_sessions += 1;
                    }
                    all_entries.push((modified, candidate.clone()));
                    let take = match &newest {
                        None => true,
                        Some((best_t, _)) => modified > *best_t,
                    };
                    if take {
                        newest = Some((modified, candidate));
                    }
                }
            }
        }
    }

    all_entries.sort_by(|a, b| b.0.cmp(&a.0));
    BrainScan {
        latest: newest.map(|(_, p)| p),
        all_entries,
        active_sessions,
        today_sessions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn incremental_jsonl_tracks_summed_prompt_ctx_and_true_cache_hit() {
        let dir = std::env::temp_dir().join(format!("gemini_chan_tr_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file_path = dir.join("transcript.jsonl");
        let _ = fs::remove_file(&file_path);

        let mut f = File::create(&file_path).unwrap();
        writeln!(f, r#"{{"step_index":0,"type":"USER_INPUT","content":"hi"}}"#).unwrap();
        writeln!(
            f,
            r#"{{"step_index":1,"model":"gemini-4-neon-xhigh","input_tokens":18401,"cache_read_tokens":408883,"output_tokens":802}}"#
        )
        .unwrap();
        f.flush().unwrap();

        let mut tracker = TranscriptTracker::new();
        let m1 = tracker.set_path(file_path.clone()).expect("first read metrics");
        assert!(m1.has_data);
        assert_eq!(m1.model_short, "Neon");
        assert_eq!(m1.thinking_effort, "极高");
        assert_eq!(m1.total_prompt_tokens, 427_284);
        assert!((m1.ctx_pct - 0.427284).abs() < 1e-4);
        assert!((m1.cache_hit_pct - (408_883.0 / 427_284.0)).abs() < 1e-4);

        // Partial line waits until newline arrives
        write!(f, r#"{{"step_index":2,"input_tokens":20000"#).unwrap();
        f.flush().unwrap();
        assert!(tracker.poll_incremental().is_none());

        writeln!(f, r#","cache_read_tokens":480000,"output_tokens":1000}}"#).unwrap();
        f.flush().unwrap();
        let m2 = tracker.poll_incremental().expect("second read metrics");
        assert_eq!(m2.total_prompt_tokens, 500_000);
        assert!((m2.ctx_pct - 0.50).abs() < 1e-4);
        assert!((m2.cache_hit_pct - 0.96).abs() < 1e-4);

        writeln!(
            f,
            r#"{{"step_index":3,"type":"USER_INPUT","content":"<USER_REQUEST>\n构建桌面宠物\n</USER_REQUEST>"}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":4,"type":"PLANNER_RESPONSE","status":"RUNNING","model":"gemini-4-hydrogen-xhigh","tool_calls":[{{"name":"read_file"}},{{"name":"edit_file","args":{{"Path":"\"d:\\\\demo_app\\\\src\\\\main.rs\""}}}},{{"name":"update_focus","args":{{"focus":"\"Running offline unit tests\""}}}}],"input_tokens":21000,"cache_read_tokens":490000,"output_tokens":500}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":5,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{{"name":"update_steps","args":{{"steps":"[{{\"status\":\"done\",\"title\":\"Step 1\"}},{{\"status\":\"in_progress\",\"title\":\"Step 2\"}}]"}}}}]}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":6,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[]}}"#
        )
        .unwrap();
        f.flush().unwrap();
        let (m3_opt, evs) = tracker.poll_incremental_events();
        let m3 = m3_opt.expect("third read session stats");
        assert_eq!(m3.session_title, "构建桌面宠物");
        assert_eq!(m3.model_short, "Hydrogen");
        assert_eq!(m3.thinking_effort, "极高");
        assert_eq!(m3.turn_count, 2);
        assert_eq!(m3.tool_calls_count, 4);
        assert_eq!(m3.total_output_tokens, 802 + 1000 + 500);
        assert!(!m3.is_running);
        assert!(evs.iter().any(|e| matches!(e, TranscriptEvent::FocusUpdated { focus } if focus == "Running offline unit tests")));
        assert!(evs.iter().any(|e| matches!(e, TranscriptEvent::StepProgress { done: 1, total: 2, active_step } if active_step == "Step 2")));
        assert!(evs.iter().any(|e| matches!(
            e,
            TranscriptEvent::ToolActivity {
                tool_name,
                file_path: Some(fp),
                ..
            } if tool_name == "edit_file" && fp.ends_with("main.rs")
        )));
        assert!(evs.iter().any(|e| matches!(e, TranscriptEvent::TurnCompleted { .. })));

        writeln!(
            f,
            r#"{{"step_index":7,"type":"PLANNER_RESPONSE","status":"RUNNING","tool_calls":[{{"name":"run_command","args":{{"CommandLine":"\"cargo test --offline\"","toolSummary":"\"Run tests\""}}}}]}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":8,"type":"GENERIC","status":"DONE","content":"Command exited with code 101.\nerror[E0382]"}}"#
        )
        .unwrap();
        f.flush().unwrap();
        let (_, evs4) = tracker.poll_incremental_events();
        assert!(evs4.iter().any(|e| matches!(
            e,
            TranscriptEvent::ToolActivity {
                command: Some(cmd),
                ..
            } if cmd == "cargo test --offline"
        )));
        assert!(evs4.iter().any(|e| matches!(
            e,
            TranscriptEvent::StepError { detail } if detail.contains("code 101")
        )));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_thinking_effort_and_width_truncation_work() {
        assert_eq!(extract_thinking_effort("gemini-4-hydrogen-xhigh"), "极高");
        assert_eq!(extract_thinking_effort("gemini-3.5-pro-high"), "高");
        assert_eq!(extract_thinking_effort("gemini-4-medium"), "中");
        assert_eq!(extract_thinking_effort("gemini-4-low"), "低");
        assert_eq!(extract_thinking_effort("gemini-flash-lite"), "极速");
        assert_eq!(extract_thinking_effort("auto"), "");
        assert_eq!(truncate_display_width("感觉还可以继续优化", 16), "感觉还可以继续…");
        assert_eq!(truncate_display_width("短标题", 16), "短标题");
    }

    #[test]
    fn model_family_and_tool_category_classification() {
        assert_eq!(model_family("claude-4-sonnet"), "claude");
        assert_eq!(model_family("gpt-5-codex"), "gpt");
        assert_eq!(model_family("o3-mini"), "gpt");
        assert_eq!(model_family("gemini-4-hydrogen-xhigh"), "gemini");
        assert_eq!(shorten_model_name("gemini-helium-xhigh"), "Helium");
        assert!(!shorten_model_name("gemini-3-preview-xyz").ends_with('-'));
        assert_eq!(model_family("flash"), "gemini");
        assert_eq!(model_family(""), "");

        assert_eq!(classify_tool_category("read_file", None), "reading");
        assert_eq!(classify_tool_category("edit_file", None), "writing");
        assert_eq!(classify_tool_category("run_command", None), "running");
        assert_eq!(classify_tool_category("search_web", None), "searching");
        assert_eq!(classify_tool_category("generate_image", None), "drawing");
        assert_eq!(classify_tool_category("ask_question", None), "asking");
        assert_eq!(classify_tool_category("swarm", None), "delegating");

        let img_args = serde_json::json!({ "TypeName": "image-generator" });
        assert_eq!(classify_tool_category("invoke_subagent", Some(&img_args)), "drawing");
        let browser_args = serde_json::json!({ "TypeName": "browser" });
        assert_eq!(classify_tool_category("invoke_subagent", Some(&browser_args)), "searching");
    }

    #[test]
    fn audit_model_effort_truncation_terminal_events_command_privacy_and_registry() {
        assert_eq!(shorten_model_name("gpt-5-pro"), "GPT-5 Pro");
        assert_eq!(extract_thinking_effort("medium"), "中");

        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_tr_audit_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("transcript.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            r#"{{"step_index":0,"type":"USER_INPUT","status":"DONE","content":"first turn"}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":1,"type":"PLANNER_RESPONSE","status":"RUNNING","model":"gpt-5-pro","tool_calls":[{{"name":"run_command","args":{{"CommandLine":"\"secret_token=abc123\""}}}}],"input_tokens":5000,"output_tokens":200}}"#
        )
        .unwrap();
        f.flush().unwrap();

        let mut tr = TranscriptTracker::new();
        let (m1_opt, evs1) = tr.set_path_mode(p.clone(), true);
        let m1 = m1_opt.expect("initial read");
        assert_eq!(m1.total_input_tokens, 5000);
        assert!(evs1.iter().any(|e| matches!(e, TranscriptEvent::TurnStarted)));
        assert!(
            !evs1.iter().any(|e| matches!(
                e,
                TranscriptEvent::ToolActivity { summary, .. } if summary.contains("secret_token")
            )),
            "run_command without toolSummary must not leak raw CommandLine"
        );

        // CANCELED clears is_running
        writeln!(
            f,
            r#"{{"step_index":2,"type":"PLANNER_RESPONSE","status":"CANCELED","tool_calls":[]}}"#
        )
        .unwrap();
        f.flush().unwrap();
        let (m2_opt, _) = tr.poll_incremental_events();
        assert!(!m2_opt.expect("cancel update").is_running);

        // File truncation resets cumulative totals
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            r#"{{"step_index":0,"type":"PLANNER_RESPONSE","status":"ERROR","input_tokens":120,"output_tokens":10}}"#
        )
        .unwrap();
        f.flush().unwrap();
        let (m3_opt, _) = tr.poll_incremental_events();
        let m3 = m3_opt.expect("truncated update");
        assert_eq!(m3.total_input_tokens, 120);
        assert!(!m3.is_running);

        // SessionRegistry emits TurnStarted/events for a newly discovered session
        let p2 = dir.join("second.jsonl");
        let mut f2 = File::create(&p2).unwrap();
        writeln!(
            f2,
            r#"{{"step_index":0,"type":"USER_INPUT","status":"DONE","content":"hi"}}"#
        )
        .unwrap();
        writeln!(
            f2,
            r#"{{"step_index":1,"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[]}}"#
        )
        .unwrap();
        f2.flush().unwrap();

        let mut reg = SessionRegistry::new();
        let empty_scan = BrainScan {
            latest: None,
            all_entries: Vec::new(),
            active_sessions: 0,
            today_sessions: 0,
        };
        let _ = reg.seed_startup(&empty_scan, SystemTime::now());
        let scan2 = BrainScan {
            latest: Some(p2.clone()),
            all_entries: vec![(SystemTime::now(), p2.clone())],
            active_sessions: 1,
            today_sessions: 1,
        };
        let upd = reg.poll_update(&scan2, None, true).expect("new session update");
        assert!(upd.switched);
        assert!(
            upd.events
                .iter()
                .any(|e| matches!(e, TranscriptEvent::TurnStarted)),
            "short turn in newly discovered session must not drop TurnStarted"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn second_pass_transcript_fixes_cover_uuid_key_subagents_errors_ctx_and_isolation() {
        let uuid_path = Path::new(r"C:\brain\11111111-2222-3333-4444-555555555555\.system_generated\logs\transcript.jsonl");
        assert_eq!(
            canonical_session_key_from_path(uuid_path),
            "11111111-2222-3333-4444-555555555555"
        );

        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_tr_p2_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("sess.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            r#"{{"step_index":0,"type":"PLANNER_RESPONSE","status":"RUNNING","model":"custom-model-v1","thinking_effort":"high","context_window":250000,"input_tokens":10000,"output_tokens":50,"tool_calls":[{{"name":"invoke_subagent","args":{{"Subagents":"[{{\"TypeName\":\"research\",\"Role\":\"helper\"}}]"}}}},{{"name":"invoke_subagent","args":{{"Subagents":"[]"}}}}]}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":1,"type":"PLANNER_RESPONSE","status":"RUNNING","thinking_effort":"auto","input_tokens":12000,"output_tokens":60}}"#
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"step_index":2,"type":"PLANNER_RESPONSE","status":"ERROR","content":"boom err"}}"#
        )
        .unwrap();
        f.flush().unwrap();

        let mut tr = TranscriptTracker::new();
        let (m_opt, evs) = tr.set_path_mode(p.clone(), true);
        let m = m_opt.unwrap();
        assert_eq!(m.context_window, Some(250000), "explicit context_window must persist");
        assert!(m.ctx_known);
        assert_eq!(m.thinking_effort, "", "explicit auto must clear effort");
        assert!(!m.is_running);
        assert!(evs.iter().any(|e| matches!(e, TranscriptEvent::SubagentLaunched { count: 1, .. })));
        assert!(evs.iter().any(|e| matches!(e, TranscriptEvent::TurnErrored { .. })));

        // Truncation to 0 bytes must emit cleared metrics
        File::create(&p).unwrap();
        let (m_zero, _) = tr.poll_incremental_events();
        let m_zero = m_zero.expect("0-byte truncation must report cleared metrics");
        assert_eq!(m_zero.total_input_tokens, 0);
        assert!(!m_zero.has_data);

        // SessionRegistry must not leak events from non-active file into active session
        let p_a = dir.join("a.jsonl");
        let p_b = dir.join("b.jsonl");
        fs::write(&p_a, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"A\"}\n").unwrap();
        let mut reg = SessionRegistry::new();
        let scan_a = BrainScan {
            latest: Some(p_a.clone()),
            all_entries: vec![(SystemTime::now(), p_a.clone())],
            active_sessions: 1,
            today_sessions: 1,
        };
        let _ = reg.seed_startup(&scan_a, SystemTime::now());
        // Write B with only a DONE status (no TurnStarted) so A remains active under hysteresis
        fs::write(&p_b, "{\"step_index\":0,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"B\"}\n").unwrap();
        let scan_ab = BrainScan {
            latest: Some(p_b.clone()),
            all_entries: vec![(SystemTime::now(), p_b.clone()), (SystemTime::now(), p_a.clone())],
            active_sessions: 2,
            today_sessions: 2,
        };
        if let Some(upd) = reg.poll_update(&scan_ab, None, true) {
            assert_eq!(upd.active_path.as_deref(), Some(p_a.as_path()));
            assert!(
                !upd.events.iter().any(|e| matches!(e, TranscriptEvent::TurnCompleted { .. })),
                "events from non-active session B must not leak into active session A"
            );
        }

        // Initial <64B file growing past 64B must not falsely trigger a reset
        let p_grow = dir.join("grow.jsonl");
        fs::write(&p_grow, "{\"step_index\":0,\"input_tokens\":100}\n").unwrap();
        let mut tr_grow = TranscriptTracker::new();
        let (mg1, _) = tr_grow.set_path_mode(p_grow.clone(), false);
        assert_eq!(mg1.unwrap().turn_count, 0);
        {
            let mut fg = fs::OpenOptions::new().append(true).open(&p_grow).unwrap();
            writeln!(fg, "{{\"step_index\":1,\"type\":\"USER_INPUT\",\"content\":\"grow beyond 64 bytes\"}}").unwrap();
            writeln!(fg, "{{\"step_index\":2,\"context_window\":200000}}").unwrap();
        }
        let (mg2, _) = tr_grow.poll_incremental_events();
        let mg2 = mg2.expect("growth past 64B should update");
        assert_eq!(mg2.total_input_tokens, 100, "growth must not reset prior input_tokens");
        assert!(mg2.ctx_known);
        assert!((mg2.ctx_pct - (100.0 / 200_000.0)).abs() < 1e-6);

        // Empty Subagents returns "" and mixed [research, image] / [image, research] each add 1
        assert_eq!(
            classify_tool_category("invoke_subagent", Some(&serde_json::json!({"Subagents": []}))),
            ""
        );
        let p_mix = dir.join("mix.jsonl");
        fs::write(
            &p_mix,
            concat!(
                "{\"step_index\":0,\"tool_calls\":[{\"name\":\"invoke_subagent\",\"args\":{\"Subagents\":[{\"TypeName\":\"research\",\"Role\":\"r1\"},{\"TypeName\":\"image-generator\",\"Role\":\"img1\"}]}}]}\n",
                "{\"step_index\":1,\"tool_calls\":[{\"name\":\"invoke_subagent\",\"args\":{\"Subagents\":[{\"TypeName\":\"image-generator\",\"Role\":\"img2\"},{\"TypeName\":\"research\",\"Role\":\"r2\"}]}}]}\n"
            ),
        )
        .unwrap();
        let mut tr_mix = TranscriptTracker::new();
        let (mm, ev_mix) = tr_mix.set_path_mode(p_mix, true);
        assert_eq!(mm.unwrap().subagent_count, 2, "each mixed batch must add exactly 1 non-image subagent");
        assert_eq!(
            ev_mix.iter().filter(|e| matches!(e, TranscriptEvent::DrawingStarted)).count(),
            2
        );
        assert_eq!(
            ev_mix.iter().filter(|e| matches!(e, TranscriptEvent::SubagentLaunched { .. })).count(),
            2
        );

        // Unsorted all_entries with >12 entries picks newest; non-emitting/hinted poll preserves TurnStarted
        let base_t = SystemTime::now();
        let mut many_entries = Vec::new();
        let mut reg2 = SessionRegistry::new();
        let p_base = dir.join("base.jsonl");
        fs::write(&p_base, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"running\"}\n").unwrap();
        let seed_scan = BrainScan {
            latest: Some(p_base.clone()),
            all_entries: vec![(base_t, p_base.clone())],
            active_sessions: 1,
            today_sessions: 1,
        };
        let _ = reg2.seed_startup(&seed_scan, base_t);
        for i in 0..13 {
            let pi = dir.join(format!("old_{i}.jsonl"));
            fs::write(&pi, "{\"step_index\":0,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\"}\n").unwrap();
            many_entries.push((base_t - Duration::from_secs(60 + i as u64), pi));
        }
        let p_new = dir.join("newest.jsonl");
        fs::write(&p_new, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"new turn\"}\n").unwrap();
        many_entries.push((base_t + Duration::from_secs(10), p_new.clone()));
        let big_scan = BrainScan {
            latest: Some(p_new.clone()),
            all_entries: many_entries,
            active_sessions: 2,
            today_sessions: 15,
        };
        // Non-emitting / hinted poll must not consume p_new's TurnStarted
        let _ = reg2.poll_update(&big_scan, Some(&p_base), true);
        let _ = reg2.poll_update(&big_scan, None, false);
        let upd_new = reg2.poll_update(&big_scan, None, true).expect("newest TurnStarted should trigger");
        assert_eq!(upd_new.active_path.as_deref(), Some(p_new.as_path()));
        assert!(upd_new.events.iter().any(|e| matches!(e, TranscriptEvent::TurnStarted)));

        // Bug #2: PLANNER_RESPONSE RUNNING with ask_question preserves WaitingInput
        let p_wait = dir.join("wait.jsonl");
        fs::write(
            &p_wait,
            "{\"step_index\":0,\"type\":\"PLANNER_RESPONSE\",\"status\":\"RUNNING\",\"tool_calls\":[{\"name\":\"ask_question\",\"args\":{\"questions\":[]}}]}\n",
        )
        .unwrap();
        let mut tr_wait = TranscriptTracker::new();
        let (mw, _) = tr_wait.set_path_mode(p_wait.clone(), true);
        assert_eq!(mw.unwrap().run_phase, RunPhase::WaitingInput);

        // Bug #12: model_family covers helium/haiku; GENERIC/DONE while stopped does not resurrect Running
        assert_eq!(model_family("gemini-4-helium"), "gemini");
        assert_eq!(model_family("claude-haiku-4"), "claude");
        {
            let mut fw = fs::OpenOptions::new().append(true).open(&p_wait).unwrap();
            writeln!(fw, "{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"ERROR\",\"content\":\"fail\"}}").unwrap();
            writeln!(fw, "{{\"step_index\":2,\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"late output\"}}").unwrap();
        }
        let (mw2, ev_wait2) = tr_wait.poll_incremental_events();
        assert_eq!(mw2.unwrap().run_phase, RunPhase::Error);
        assert!(
            !ev_wait2.iter().any(|e| matches!(e, TranscriptEvent::StepSucceeded)),
            "late GENERIC/DONE when stopped must not emit StepSucceeded"
        );

        // Model switch without input_tokens immediately recomputes context_window / ctx_known
        let p_mod = dir.join("mod.jsonl");
        fs::write(&p_mod, "{\"step_index\":0,\"model\":\"gemini-4-neon\",\"input_tokens\":100000}\n").unwrap();
        let mut tr_mod = TranscriptTracker::new();
        let (mm1, _) = tr_mod.set_path_mode(p_mod.clone(), false);
        assert_eq!(mm1.unwrap().context_window, Some(1_000_000));
        {
            let mut fm = fs::OpenOptions::new().append(true).open(&p_mod).unwrap();
            writeln!(fm, "{{\"step_index\":1,\"model\":\"unknown-custom-x\"}}").unwrap();
        }
        let (mm2, _) = tr_mod.poll_incremental_events();
        let mm2 = mm2.unwrap();
        assert_eq!(mm2.context_window, None);
        assert!(!mm2.ctx_known);
        assert_eq!(mm2.ctx_pct, 0.0);

        // Partial first poll (no '\n') followed by overwrite must not falsely reset on poll 3
        let p_part = dir.join("part.jsonl");
        fs::write(&p_part, "{\"step_index\":0,\"type\":\"USER_INPUT\"").unwrap();
        let mut tr_part = TranscriptTracker::new();
        let _ = tr_part.set_path_mode(p_part.clone(), true);
        fs::write(&p_part, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"fresh\"}\n").unwrap();
        let (_, ev_p2) = tr_part.poll_incremental_events();
        assert_eq!(ev_p2.iter().filter(|e| matches!(e, TranscriptEvent::TurnStarted)).count(), 1);
        let (_, ev_p3) = tr_part.poll_incremental_events();
        assert!(ev_p3.is_empty(), "poll 3 must not false-reset and re-emit poll 2 events");

        // Truncation with partial rewrite (no '\n' yet) must emit cleared metrics
        fs::write(&p_part, "{\"step_index\":0").unwrap();
        let (m_trunc, _) = tr_part.poll_incremental_events();
        assert!(m_trunc.is_some(), "truncation with partial line must emit cleared metrics");

        // Windows slash/case normalization keeps one tracker and delivers deferred TurnCompleted
        #[cfg(windows)]
        {
            let p_slash = PathBuf::from(p_a.to_string_lossy().replace('\\', "/").to_ascii_uppercase());
            assert_eq!(normalize_session_path(&p_a), normalize_session_path(&p_slash));
        }
        let mut reg3 = SessionRegistry::new();
        let scan3_a = BrainScan {
            latest: Some(p_a.clone()),
            all_entries: vec![(base_t, p_a.clone())],
            active_sessions: 1,
            today_sessions: 1,
        };
        let _ = reg3.seed_startup(&scan3_a, base_t);
        // Mark A running and B already tracked with TurnCompleted while A stays active
        fs::write(&p_a, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"run\"}\n").unwrap();
        fs::write(&p_b, "{\"step_index\":0,\"type\":\"USER_INPUT\",\"content\":\"b\"}\n").unwrap();
        let scan3_ab = BrainScan {
            latest: Some(p_a.clone()),
            all_entries: vec![(base_t, p_a.clone()), (base_t, p_b.clone())],
            active_sessions: 2,
            today_sessions: 2,
        };
        let _ = reg3.poll_update(&scan3_ab, None, true);
        // Switch back to A via hint first, then append TurnCompleted to B while A is active
        let _ = reg3.poll_update(&scan3_ab, Some(&p_a), true);
        {
            let mut fb = fs::OpenOptions::new().append(true).open(&p_b).unwrap();
            writeln!(fb, "{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\"}}").unwrap();
        }
        let _ = reg3.poll_update(&scan3_ab, None, true);
        // Non-emitting HintPath poll must NOT discard B's deferred TurnCompleted
        let _ = reg3.poll_update(&scan3_ab, Some(&p_b), false);
        let upd_b = reg3.poll_update(&scan3_ab, Some(&p_b), true).expect("switch to B delivers deferred completion");
        assert!(upd_b.events.iter().any(|e| matches!(e, TranscriptEvent::TurnCompleted { .. })));

        let _ = fs::remove_dir_all(&dir);
    }
}
