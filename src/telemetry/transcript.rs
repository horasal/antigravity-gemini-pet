use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_prompt_tokens: u64,
    pub output_tokens: u64,
    pub ctx_pct: f32,
    pub cache_hit_pct: f32,
    pub delta_k: f32,
    pub context_window: u64,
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
}

pub fn model_family(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") || m.contains("anthropic") || m.contains("opus") || m.contains("sonnet") {
        "claude"
    } else if m.contains("gpt") || m.contains("openai") || m.contains("o3") || m.contains("o4") {
        "gpt"
    } else if m.contains("gemini")
        || m.contains("neon")
        || m.contains("hydrogen")
        || m.contains("carbon")
        || m.contains("argon")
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
        let tn = args
            .and_then(|a| a.get("TypeName").or_else(|| a.get("type_name")))
            .and_then(unwrap_arg_str)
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
    pub active_sessions: usize,
    pub today_sessions: usize,
}

pub fn model_context_window(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") {
        200_000
    } else if m.contains("gpt-4o") || m.contains("o3") || m.contains("o4") {
        200_000
    } else if m.contains("gemini") || m.is_empty() || m == "auto" {
        1_000_000
    } else {
        1_000_000
    }
}

pub fn shorten_model_name(model: &str) -> String {
    let m = model.to_ascii_lowercase();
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
    } else if m.contains("pro") {
        "Gemini Pro".into()
    } else if m.contains("flash-lite") {
        "Flash Lite".into()
    } else if m.contains("flash") {
        "Flash".into()
    } else if m.contains("opus") {
        "Opus".into()
    } else if m.contains("sonnet") {
        "Sonnet".into()
    } else if is_empty_or_trimmed_empty(&model) {
        String::new()
    } else {
        model
            .chars()
            .take(14)
            .collect::<String>()
            .trim_end_matches(|c: char| c == '-' || c == '_' || c.is_whitespace())
            .to_string()
    }
}

fn is_empty_or_trimmed_empty(s: &str) -> bool {
    s.trim().is_empty()
}

/// Maps model identifier or reasoning level into a concise thinking effort tier label.
pub fn extract_thinking_effort(model: &str) -> String {
    let m = model.to_ascii_lowercase();
    if m.contains("xhigh") || m.contains("extra_high") || m.contains("extra-high") {
        "极高".into()
    } else if m.ends_with("high") || m.contains("-high") || m.contains("_high") {
        "高".into()
    } else if m.contains("-medium") || m.contains("_medium") || m.contains("-med") {
        "中".into()
    } else if m.ends_with("low") || m.contains("-low") || m.contains("_low") {
        "低".into()
    } else if m.contains("minimal") || m.contains("-none") || m.contains("flash-lite") {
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
            metrics: TranscriptMetrics {
                context_window: 1_000_000,
                ..Default::default()
            },
        }
    }

    pub fn set_path(&mut self, path: PathBuf) -> Option<TranscriptMetrics> {
        if self.path.as_ref() == Some(&path) {
            return self.poll_incremental();
        }
        let active = self.metrics.active_sessions;
        let today = self.metrics.today_sessions;
        self.path = Some(path);
        self.cursor = 0;
        self.prev_total_tokens = 0;
        self.metrics = TranscriptMetrics {
            context_window: 1_000_000,
            active_sessions: active,
            today_sessions: today,
            ..Default::default()
        };
        self.poll_incremental_inner(false).0
    }

    pub fn apply_brain_scan(&mut self, scan: &BrainScan) {
        self.metrics.active_sessions = scan.active_sessions;
        self.metrics.today_sessions = scan.today_sessions;
    }

    /// Reads newly appended complete JSONL lines without emitting backlog notifications.
    pub fn poll_incremental(&mut self) -> Option<TranscriptMetrics> {
        self.poll_incremental_inner(false).0
    }

    /// Reads newly appended complete JSONL lines and emits structured live telemetry events.
    pub fn poll_incremental_events(&mut self) -> (Option<TranscriptMetrics>, Vec<TranscriptEvent>) {
        self.poll_incremental_inner(true)
    }

    fn poll_incremental_inner(
        &mut self,
        emit_events: bool,
    ) -> (Option<TranscriptMetrics>, Vec<TranscriptEvent>) {
        let mut events = Vec::new();
        let Some(path) = self.path.as_ref() else {
            return (None, events);
        };
        let Ok(meta) = fs::metadata(path) else {
            return (None, events);
        };
        let file_len = meta.len();
        if file_len < self.cursor {
            self.cursor = 0;
            self.prev_total_tokens = 0;
        }
        if file_len == self.cursor {
            return (None, events);
        }

        let Ok(mut file) = File::open(path) else {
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
            return (None, events);
        };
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

        (updated.then(|| self.metrics.clone()), events)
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
            if !eff.is_empty() {
                self.metrics.thinking_effort = eff;
            }
            updated = true;
        }
        if let Some(level) = v
            .get("thinking_level")
            .or_else(|| v.get("reasoning_effort"))
            .and_then(|s| s.as_str())
        {
            let eff = extract_thinking_effort(level);
            if !eff.is_empty() {
                self.metrics.thinking_effort = eff;
                updated = true;
            }
        }

        if line_type == "USER_INPUT" {
            self.metrics.turn_count = self.metrics.turn_count.saturating_add(1);
            self.metrics.turn_tool_count = 0;
            self.metrics.subagent_count = 0;
            if let Some(content) = v.get("content").and_then(|s| s.as_str()) {
                let is_compacted_only =
                    content.contains("<CONTEXT_SUMMARY>") && !content.contains("<USER_REQUEST>");
                if is_compacted_only {
                    self.metrics.tool_category = "compacting".into();
                    if let Some(ev) = events.as_deref_mut() {
                        ev.push(TranscriptEvent::ContextCompacted);
                    }
                }
                if !is_compacted_only || self.metrics.session_title.is_empty() {
                    let title = summarize_session_title(content);
                    if !title.is_empty() {
                        self.metrics.session_title = title;
                    }
                }
            }
            self.metrics.is_running = true;
            self.metrics.live_status = "思考中…".into();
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
                for tc in tcs {
                    self.ingest_tool_call_activity(tc, events.as_deref_mut());
                }
                updated = true;
            }
        }

        if line_type == "GENERIC" {
            let content = v.get("content").and_then(|s| s.as_str()).unwrap_or("");
            if status == "ERROR" {
                self.metrics.live_status = "步骤出错".into();
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::StepError {
                        detail: first_non_empty_line(content),
                    });
                }
                updated = true;
            } else if status == "DONE" {
                if let Some(err_detail) = detect_command_failure(content) {
                    self.metrics.live_status = "命令报错".into();
                    if let Some(ev) = events.as_deref_mut() {
                        ev.push(TranscriptEvent::StepError { detail: err_detail });
                    }
                    updated = true;
                } else if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::StepSucceeded);
                }
            }
        }

        if line_type == "PLANNER_RESPONSE" {
            let no_tools = tool_calls.map(|t| t.is_empty()).unwrap_or(true);
            if status == "RUNNING" {
                if !self.metrics.is_running {
                    self.metrics.is_running = true;
                    updated = true;
                }
            } else if status == "DONE" && no_tools {
                let tool_count = self.metrics.turn_tool_count;
                self.metrics.is_running = false;
                self.metrics.tool_category.clear();
                self.metrics.subagent_count = 0;
                self.metrics.live_status.clear();
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::TurnCompleted { tool_count });
                }
                updated = true;
            }
        } else if !status.is_empty() && line_type != "USER_INPUT" {
            let running = status == "RUNNING";
            if running && !self.metrics.is_running {
                self.metrics.is_running = true;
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

        let Some(input_tokens) = input else {
            return updated;
        };

        let window = model_context_window(&self.metrics.model);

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
        self.metrics.output_tokens = output;
        self.metrics.total_output_tokens = self.metrics.total_output_tokens.saturating_add(output);
        self.metrics.context_window = window;
        self.metrics.ctx_pct = (total_prompt as f32 / window as f32).clamp(0.0, 1.0);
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
                        self.metrics.live_status = truncate_display_width(&focus, 18);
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
                        .or_else(|| items.iter().rev().find(|s| s.get("status").and_then(|v| v.as_str()) == Some("done")))
                        .and_then(|s| s.get("title").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if total > 0 {
                        self.metrics.live_status = if active_step.is_empty() {
                            format!("步骤 {done}/{total}")
                        } else {
                            format!("{done}/{total} {}", truncate_display_width(&active_step, 12))
                        };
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
                self.metrics.live_status = "等待确认".into();
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::WaitingUserInput);
                }
            }
            "exit_plan_mode" | "enter_plan_mode" => {
                let entering_exec = name == "exit_plan_mode";
                self.metrics.live_status = if entering_exec {
                    "开始执行".into()
                } else {
                    "复核方案".into()
                };
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::PlanTransition { entering_exec });
                }
            }
            "run_command" => {
                let command = args
                    .and_then(|a| a.get("CommandLine").or_else(|| a.get("command")))
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty());
                let summary = args
                    .and_then(|a| a.get("toolSummary").or_else(|| a.get("CommandLine")))
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "运行命令".into());
                self.metrics.live_status = truncate_display_width(&summary, 18);
                if let Some(ev) = events.as_deref_mut() {
                    ev.push(TranscriptEvent::ToolActivity {
                        summary,
                        tool_name: name.to_string(),
                        command,
                        file_path: None,
                    });
                }
            }
            "edit_file" | "write_file" => {
                let verb = if name == "edit_file" { "修改" } else { "写入" };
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
                    .unwrap_or_else(|| "文件".into());
                let summary = format!("{verb} {base}");
                self.metrics.live_status = truncate_display_width(&summary, 18);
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
                let role = args
                    .and_then(|a| a.get("Role"))
                    .and_then(unwrap_arg_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "子任务协作".into());
                let subagent_type = args
                    .and_then(|a| a.get("TypeName").or_else(|| a.get("type_name")))
                    .and_then(unwrap_arg_str)
                    .unwrap_or_default();
                let is_img = subagent_type.to_ascii_lowercase().contains("image");
                self.metrics.subagent_count = self.metrics.subagent_count.saturating_add(1);
                self.metrics.live_status = if is_img {
                    "绘图生成中".into()
                } else {
                    "子任务协作".into()
                };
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
            "read_file" | "search_web" => {
                let mut touched_path = None;
                if name == "read_file" {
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
                let summary = if name == "read_file" {
                    touched_path
                        .as_deref()
                        .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                        .map(|b| format!("阅读 {b}"))
                        .unwrap_or_else(|| "阅读源码中".into())
                } else {
                    "检索资料中".into()
                };
                if self.metrics.live_status.is_empty() {
                    self.metrics.live_status = truncate_display_width(&summary, 18);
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
    let mut newest: Option<(SystemTime, PathBuf)> = None;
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
                        if age.as_secs() <= 86_400 {
                            today_sessions += 1;
                        }
                    }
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

    BrainScan {
        latest: newest.map(|(_, p)| p),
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
}
