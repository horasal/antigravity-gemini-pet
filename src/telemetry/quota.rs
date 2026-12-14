use chrono::{DateTime, Utc};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Default)]
pub struct QuotaStatus {
    pub available: bool,
    pub quota_pct: Option<f32>,
    pub gemini_5h: Option<f32>,
    pub gemini_5h_reset: Option<String>,
    pub gemini_weekly: Option<f32>,
    pub gemini_weekly_reset: Option<String>,
    pub third_party_5h: Option<f32>,
    pub third_party_weekly: Option<f32>,
}

pub fn resolve_agy_binary(configured: Option<&str>) -> String {
    if let Some(custom) = configured {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("agy").join("bin").join("agy.exe"));
        candidates.push(local.join("Programs").join("agy").join("agy.exe"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join("agy.exe"));
        candidates.push(home.join(".gemini").join("antigravity").join("bin").join("agy.exe"));
        candidates.push(home.join("scoop").join("shims").join("agy.exe"));
    }
    if let Some(roaming) = dirs::config_dir() {
        candidates.push(roaming.join("npm").join("agy.cmd"));
    }

    for p in candidates {
        if p.exists() {
            return p.to_string_lossy().into_owned();
        }
    }
    "agy".to_string()
}

pub struct QuotaTracker {
    bin: String,
    min_interval: Duration,
    force_floor: Duration,
    last_attempt: Option<Instant>,
    in_flight: bool,
    shared: Arc<Mutex<QuotaStatus>>,
}

impl QuotaTracker {
    pub fn new(agy_bin: Option<String>) -> Self {
        let resolved = resolve_agy_binary(agy_bin.as_deref());
        tracing::info!("Resolved agy CLI binary: {}", resolved);
        Self {
            bin: resolved,
            min_interval: Duration::from_secs(15 * 60),
            force_floor: Duration::from_secs(60),
            last_attempt: None,
            in_flight: false,
            shared: Arc::new(Mutex::new(QuotaStatus::default())),
        }
    }

    /// Triggers an asynchronous `agy usage --json` check strictly gated by ToS throttling.
    pub fn maybe_refresh<F>(&mut self, force: bool, on_done: F)
    where
        F: Fn(QuotaStatus) + Send + 'static,
    {
        if self.in_flight {
            return;
        }
        let now = Instant::now();
        if let Some(prev) = self.last_attempt {
            let elapsed = now.duration_since(prev);
            let required = if force { self.force_floor } else { self.min_interval };
            if elapsed < required {
                return;
            }
        }

        self.last_attempt = Some(now);
        self.in_flight = true;
        let bin = self.bin.clone();
        let shared = Arc::clone(&self.shared);

        thread::Builder::new()
            .name("agy-quota-query".into())
            .spawn(move || {
                let result = query_agy_usage(&bin);
                tracing::info!(
                    "Quota refresh result: available={}, gemini_5h={:?}, gemini_weekly={:?}",
                    result.available,
                    result.gemini_5h,
                    result.gemini_weekly
                );
                if let Ok(mut guard) = shared.lock() {
                    *guard = result.clone();
                }
                on_done(result);
            })
            .ok();
    }

    pub fn mark_finished(&mut self) {
        self.in_flight = false;
    }
}

fn query_agy_usage(bin: &str) -> QuotaStatus {
    let mut cmd = Command::new(bin);
    cmd.args(["usage", "--json"]);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let out = match cmd.output() {
        Ok(o) => o,
        Err(err) => {
            tracing::debug!("Failed to invoke {bin} usage --json: {err}");
            return QuotaStatus::default();
        }
    };
    if !out.status.success() {
        tracing::debug!("{} exited with status {}", bin, out.status);
        return QuotaStatus::default();
    }
    let Ok(text) = std::str::from_utf8(&out.stdout) else {
        return QuotaStatus::default();
    };
    parse_agy_usage_json(text).unwrap_or_default()
}

pub fn parse_agy_usage_json(raw: &str) -> Option<QuotaStatus> {
    parse_agy_usage_json_at(raw, Utc::now())
}

pub fn parse_agy_usage_json_at(raw: &str, now: DateTime<Utc>) -> Option<QuotaStatus> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;

    // 1. Official Antigravity `command.data.groups[].buckets[]` format
    if let Some(groups) = v
        .pointer("/command/data/groups")
        .or_else(|| v.pointer("/data/groups"))
        .or_else(|| v.get("groups"))
        .and_then(|g| g.as_array())
    {
        let mut status = QuotaStatus::default();
        for group in groups {
            let group_name = group
                .get("name")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_gemini = group_name.contains("gemini");
            let is_3p = group_name.contains("claude") || group_name.contains("gpt");
            let Some(buckets) = group.get("buckets").and_then(|b| b.as_array()) else {
                continue;
            };
            for b in buckets {
                let id = b.get("id").and_then(|s| s.as_str()).unwrap_or("");
                let window = b.get("window").and_then(|s| s.as_str()).unwrap_or("");
                let frac = b
                    .get("remaining_fraction")
                    .or_else(|| b.get("remainingFraction"))
                    .and_then(|n| n.as_f64())
                    .map(|f| (f as f32).clamp(0.0, 1.0));
                let reset = b
                    .get("reset_time")
                    .or_else(|| b.get("resetTime"))
                    .and_then(|s| s.as_str())
                    .and_then(|ts| format_reset_countdown(ts, now));

                if id == "gemini-5h" || (is_gemini && window == "5h") {
                    status.gemini_5h = frac;
                    status.gemini_5h_reset = reset;
                } else if id == "gemini-weekly" || (is_gemini && window == "weekly") {
                    status.gemini_weekly = frac;
                    status.gemini_weekly_reset = reset;
                } else if id == "3p-5h" || (is_3p && window == "5h") {
                    status.third_party_5h = frac;
                } else if id == "3p-weekly" || (is_3p && window == "weekly") {
                    status.third_party_weekly = frac;
                }
            }
        }
        status.quota_pct = status.gemini_5h.or(status.gemini_weekly).or(status.third_party_5h);
        if status.quota_pct.is_some() {
            status.available = true;
            return Some(status);
        }
    }

    // 2. Fallback flat/legacy shapes
    let pct = extract_remaining_pct(&v)?;
    let clamped = pct.clamp(0.0, 1.0);
    Some(QuotaStatus {
        available: true,
        quota_pct: Some(clamped),
        gemini_5h: Some(clamped),
        ..Default::default()
    })
}

fn format_reset_countdown(iso: &str, now: DateTime<Utc>) -> Option<String> {
    let trimmed = iso.trim();
    if trimmed.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_rfc3339(trimmed).ok()?.with_timezone(&Utc);
    let secs = (dt - now).num_seconds();
    if secs <= 0 {
        return Some("即将刷新".into());
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours >= 24 {
        let days = hours / 24;
        let rem_h = hours % 24;
        Some(format!("{days}d{rem_h}h"))
    } else if hours > 0 {
        Some(format!("{hours}h{rem_m:02}m"))
    } else {
        Some(format!("{rem_m}m"))
    }
}

fn extract_remaining_pct(v: &Value) -> Option<f32> {
    for key in [
        "remainingPercent",
        "remaining_percent",
        "remaining_fraction",
        "quotaPct",
        "quota_pct",
        "remainingPct",
    ] {
        if let Some(num) = v.get(key).and_then(|x| x.as_f64()) {
            return Some(normalize_pct(num as f32));
        }
    }
    if let (Some(rem), Some(lim)) = (
        v.get("remaining").and_then(|x| x.as_f64()),
        v.get("limit").and_then(|x| x.as_f64()),
    ) {
        if lim > 0.0 {
            return Some((rem / lim) as f32);
        }
    }
    if let Some(arr) = v.get("buckets").or_else(|| v.get("quotas")).and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(p) = extract_remaining_pct(item) {
                return Some(p);
            }
        }
    }
    for sub in ["fiveHour", "5h", "primary", "session", "usage"] {
        if let Some(child) = v.get(sub) {
            if let Some(p) = extract_remaining_pct(child) {
                return Some(p);
            }
        }
    }
    None
}

fn normalize_pct(raw: f32) -> f32 {
    if raw > 1.0 {
        (raw / 100.0).clamp(0.0, 1.0)
    } else {
        raw.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_agy_usage_json_payload_and_countdown() {
        let raw = r#"{
          "conversation_id": "",
          "status": "SUCCESS",
          "command": {
            "name": "usage",
            "data": {
              "groups": [
                {
                  "name": "Gemini Models",
                  "buckets": [
                    {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.9203568,"reset_time":"2026-12-19T23:09:55Z"},
                    {"id":"gemini-5h","window":"5h","remaining_fraction":0.7171089,"reset_time":"2026-12-13T08:12:28Z"}
                  ]
                },
                {
                  "name": "Claude and GPT models",
                  "buckets": [
                    {"id":"3p-weekly","window":"weekly","remaining_fraction":1},
                    {"id":"3p-5h","window":"5h","remaining_fraction":1}
                  ]
                }
              ]
            }
          }
        }"#;
        let now = DateTime::parse_from_rfc3339("2026-12-13T04:01:28Z")
            .unwrap()
            .with_timezone(&Utc);
        let q = parse_agy_usage_json_at(raw, now).expect("must parse official agy usage JSON");
        assert!(q.available);
        assert!((q.gemini_5h.unwrap() - 0.7171089).abs() < 1e-4);
        assert!((q.gemini_weekly.unwrap() - 0.9203568).abs() < 1e-4);
        assert!((q.third_party_5h.unwrap() - 1.0).abs() < 1e-4);
        assert_eq!(q.gemini_5h_reset.as_deref(), Some("4h11m"));
    }

    #[test]
    fn parses_legacy_usage_shapes() {
        let a = parse_agy_usage_json(r#"{"remainingPercent": 72.5}"#).unwrap();
        assert!(a.available);
        assert!((a.quota_pct.unwrap() - 0.725).abs() < 1e-4);
        assert!(parse_agy_usage_json("{invalid").is_none());
    }
}
