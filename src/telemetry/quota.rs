use crate::i18n::Lang;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrimaryQuota {
    pub pct: f32,
    pub window_label: &'static str,
    pub reset_at: Option<DateTime<Utc>>,
    pub secondary_pct: Option<f32>,
    pub secondary_label: &'static str,
    pub is_third_party: bool,
    pub secondary_reset_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct QuotaStatus {
    pub available: bool,
    pub quota_pct: Option<f32>,
    pub gemini_5h: Option<f32>,
    pub gemini_5h_reset: Option<String>,
    pub gemini_5h_reset_at: Option<DateTime<Utc>>,
    pub gemini_weekly: Option<f32>,
    pub gemini_weekly_reset: Option<String>,
    pub gemini_weekly_reset_at: Option<DateTime<Utc>>,
    pub third_party_5h: Option<f32>,
    pub third_party_5h_reset_at: Option<DateTime<Utc>>,
    pub third_party_weekly: Option<f32>,
    pub third_party_weekly_reset_at: Option<DateTime<Utc>>,
}

impl QuotaStatus {
    pub fn resolve_primary(&self, model_family: &str) -> Option<PrimaryQuota> {
        let fam = model_family.to_ascii_lowercase();
        let prefer_3p = fam == "claude" || fam == "gpt";
        if prefer_3p {
            if let Some(pct) = self.third_party_5h {
                return Some(PrimaryQuota {
                    pct,
                    window_label: "5h",
                    reset_at: self.third_party_5h_reset_at,
                    secondary_pct: self.third_party_weekly,
                    secondary_label: "Wk",
                    is_third_party: true,
                    secondary_reset_at: self.third_party_weekly_reset_at,
                });
            }
            if let Some(pct) = self.third_party_weekly {
                return Some(PrimaryQuota {
                    pct,
                    window_label: "Wk",
                    reset_at: self.third_party_weekly_reset_at,
                    secondary_pct: self.gemini_5h,
                    secondary_label: "G5h",
                    is_third_party: true,
                    secondary_reset_at: self.gemini_5h_reset_at,
                });
            }
        }
        if let Some(pct) = self.gemini_5h {
            return Some(PrimaryQuota {
                pct,
                window_label: "5h",
                reset_at: self.gemini_5h_reset_at,
                secondary_pct: self.gemini_weekly,
                secondary_label: "Wk",
                is_third_party: false,
                secondary_reset_at: self.gemini_weekly_reset_at,
            });
        }
        if let Some(pct) = self.gemini_weekly {
            return Some(PrimaryQuota {
                pct,
                window_label: "Wk",
                reset_at: self.gemini_weekly_reset_at,
                secondary_pct: self.third_party_5h,
                secondary_label: "3P",
                is_third_party: false,
                secondary_reset_at: self.third_party_5h_reset_at,
            });
        }
        if let Some(pct) = self.third_party_5h {
            return Some(PrimaryQuota {
                pct,
                window_label: "5h",
                reset_at: self.third_party_5h_reset_at,
                secondary_pct: self.third_party_weekly,
                secondary_label: "Wk",
                is_third_party: true,
                secondary_reset_at: self.third_party_weekly_reset_at,
            });
        }
        self.third_party_weekly.map(|pct| PrimaryQuota {
            pct,
            window_label: "Wk",
            reset_at: self.third_party_weekly_reset_at,
            secondary_pct: None,
            secondary_label: "",
            is_third_party: true,
            secondary_reset_at: None,
        })
    }
}

pub fn format_countdown_from(reset_at: DateTime<Utc>, now: DateTime<Utc>, lang: Lang) -> String {
    let secs = (reset_at - now).num_seconds();
    if secs <= 0 {
        return match lang {
            Lang::Zh => "即将刷新".into(),
            Lang::En => "Soon".into(),
        };
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours >= 24 {
        let days = hours / 24;
        let rem_h = hours % 24;
        format!("{days}d{rem_h}h")
    } else if hours > 0 {
        format!("{hours}h{rem_m:02}m")
    } else if rem_m > 0 {
        format!("{rem_m}m")
    } else {
        "<1m".into()
    }
}

pub fn format_hud_reset_from(reset_at: DateTime<Utc>, now: DateTime<Utc>, lang: Lang) -> String {
    let secs = (reset_at - now).num_seconds();
    if secs <= 0 {
        return match lang {
            Lang::Zh => "即将刷新".into(),
            Lang::En => "Soon".into(),
        };
    }
    if secs < 60 {
        return match lang {
            Lang::Zh => "<1分钟".into(),
            Lang::En => "<1m".into(),
        };
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours >= 24 {
        let days = hours / 24;
        let rem_h = hours % 24;
        match lang {
            Lang::Zh => {
                if rem_h > 0 {
                    format!("{days}天{rem_h}h后")
                } else {
                    format!("{days}天后")
                }
            }
            Lang::En => {
                if rem_h > 0 {
                    format!("in {days}d{rem_h}h")
                } else {
                    format!("in {days}d")
                }
            }
        }
    } else if hours > 0 {
        match lang {
            Lang::Zh => {
                if rem_m > 0 {
                    format!("{hours}h{rem_m:02}m后")
                } else {
                    format!("{hours}小时后")
                }
            }
            Lang::En => {
                if rem_m > 0 {
                    format!("in {hours}h{rem_m:02}m")
                } else {
                    format!("in {hours}h")
                }
            }
        }
    } else {
        match lang {
            Lang::Zh => format!("{rem_m}分钟后"),
            Lang::En => format!("in {rem_m}m"),
        }
    }
}

pub fn format_hud_reset_fallback(raw: &str, lang: Lang) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t == "即将刷新" || t.eq_ignore_ascii_case("soon") {
        return match lang {
            Lang::Zh => "即将刷新".into(),
            Lang::En => "Soon".into(),
        };
    }
    match lang {
        Lang::Zh => format!("{t}后"),
        Lang::En => format!("in {t}"),
    }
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

struct InFlightGuard(Arc<AtomicBool>);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct QuotaTracker {
    bin: String,
    min_interval: Duration,
    force_floor: Duration,
    last_attempt: Option<Instant>,
    in_flight: Arc<AtomicBool>,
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
            in_flight: Arc::new(AtomicBool::new(false)),
            shared: Arc::new(Mutex::new(QuotaStatus::default())),
        }
    }

    /// Triggers an asynchronous `agy usage --json` check strictly gated by ToS throttling.
    pub fn maybe_refresh<F>(&mut self, force: bool, on_done: F)
    where
        F: Fn(QuotaStatus) + Send + 'static,
    {
        if self.in_flight.load(Ordering::Acquire) {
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

        if self
            .in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.last_attempt = Some(now);
        let bin = self.bin.clone();
        let shared = Arc::clone(&self.shared);
        let flag = Arc::clone(&self.in_flight);

        let spawned = thread::Builder::new()
            .name("agy-quota-query".into())
            .spawn(move || {
                let _guard = InFlightGuard(flag);
                let result = query_agy_usage(&bin);
                tracing::info!(
                    "Quota refresh result: available={}, gemini_5h={:?}, gemini_weekly={:?}, 3p_5h={:?}, 3p_weekly={:?}",
                    result.available,
                    result.gemini_5h,
                    result.gemini_weekly,
                    result.third_party_5h,
                    result.third_party_weekly
                );
                if let Ok(mut guard) = shared.lock() {
                    *guard = result.clone();
                }
                on_done(result);
            });
        if let Err(err) = spawned {
            tracing::warn!("Failed to spawn quota query thread: {err}");
            self.in_flight.store(false, Ordering::Release);
        }
    }

    pub fn mark_finished(&mut self) {
        self.in_flight.store(false, Ordering::Release);
    }
}

fn query_agy_usage(bin: &str) -> QuotaStatus {
    let mut cmd = Command::new(bin);
    cmd.args(["usage", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            tracing::debug!("Failed to invoke {bin} usage --json: {err}");
            return QuotaStatus::default();
        }
    };

    let stdout_handle = child.stdout.take().map(|mut stdout| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + Duration::from_secs(18);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    tracing::warn!("{bin} usage --json timed out after 18s; terminating");
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                tracing::debug!("try_wait failed for {bin}: {err}");
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let Some(st) = status else {
        return QuotaStatus::default();
    };
    if !st.success() {
        tracing::debug!("{} exited with status {}", bin, st);
        return QuotaStatus::default();
    }
    let bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let Ok(text) = std::str::from_utf8(&bytes) else {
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
                let reset_at = b
                    .get("reset_time")
                    .or_else(|| b.get("resetTime"))
                    .and_then(|s| s.as_str())
                    .and_then(parse_reset_time);
                let reset_str = reset_at.map(|dt| format_countdown_from(dt, now, Lang::Zh));

                if id == "gemini-5h" || (is_gemini && window == "5h") {
                    status.gemini_5h = frac;
                    status.gemini_5h_reset_at = reset_at;
                    status.gemini_5h_reset = reset_str;
                } else if id == "gemini-weekly" || (is_gemini && window == "weekly") {
                    status.gemini_weekly = frac;
                    status.gemini_weekly_reset_at = reset_at;
                    status.gemini_weekly_reset = reset_str;
                } else if id == "3p-5h" || (is_3p && window == "5h") {
                    status.third_party_5h = frac;
                    status.third_party_5h_reset_at = reset_at;
                } else if id == "3p-weekly" || (is_3p && window == "weekly") {
                    status.third_party_weekly = frac;
                    status.third_party_weekly_reset_at = reset_at;
                }
            }
        }
        status.quota_pct = status
            .gemini_5h
            .or(status.gemini_weekly)
            .or(status.third_party_5h)
            .or(status.third_party_weekly);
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

fn parse_reset_time(iso: &str) -> Option<DateTime<Utc>> {
    let trimmed = iso.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn extract_remaining_pct(v: &Value) -> Option<f32> {
    // Explicit percent keys are ALWAYS interpreted in [0, 100] (so remainingPercent: 1 => 1%, not 100%).
    for key in [
        "remainingPercent",
        "remaining_percent",
        "quotaPct",
        "quota_pct",
        "remainingPct",
    ] {
        if let Some(num) = v.get(key).and_then(|x| x.as_f64()) {
            return Some(((num as f32) / 100.0).clamp(0.0, 1.0));
        }
    }
    // Explicit fraction keys are ALWAYS interpreted in [0, 1].
    for key in ["remaining_fraction", "remainingFraction"] {
        if let Some(num) = v.get(key).and_then(|x| x.as_f64()) {
            return Some((num as f32).clamp(0.0, 1.0));
        }
    }
    if let (Some(rem), Some(lim)) = (
        v.get("remaining").and_then(|x| x.as_f64()),
        v.get("limit").and_then(|x| x.as_f64()),
    ) {
        if lim > 0.0 {
            return Some(((rem / lim) as f32).clamp(0.0, 1.0));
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

    #[test]
    fn remaining_percent_one_is_one_percent_and_resolve_primary_picks_3p() {
        let low = parse_agy_usage_json(r#"{"remainingPercent": 1}"#).unwrap();
        assert!((low.gemini_5h.unwrap() - 0.01).abs() < 1e-5);

        let weekly_only = QuotaStatus {
            available: true,
            third_party_weekly: Some(0.42),
            ..Default::default()
        };
        let p_claude = weekly_only.resolve_primary("claude").expect("3p weekly");
        assert!((p_claude.pct - 0.42).abs() < 1e-5);
        assert_eq!(p_claude.window_label, "Wk");

        let empty = QuotaStatus::default();
        assert!(empty.resolve_primary("gemini").is_none());
        assert!(empty.resolve_primary("claude").is_none());
    }

    #[test]
    fn primary_quota_metadata_and_hud_reset_formatting() {
        let now = DateTime::parse_from_rfc3339("2026-12-23T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let at_0 = now - chrono::Duration::seconds(5);
        let at_30s = now + chrono::Duration::seconds(30);
        let at_15m = now + chrono::Duration::minutes(15);
        let at_3h = now + chrono::Duration::hours(3);
        let at_4h11m = now + chrono::Duration::minutes(4 * 60 + 11);
        let at_2d = now + chrono::Duration::hours(48);
        let at_5d12h = now + chrono::Duration::hours(5 * 24 + 12);

        assert_eq!(format_countdown_from(at_30s, now, Lang::Zh), "<1m");
        assert_eq!(format_hud_reset_from(at_0, now, Lang::Zh), "即将刷新");
        assert_eq!(format_hud_reset_from(at_0, now, Lang::En), "Soon");
        assert_eq!(format_hud_reset_from(at_30s, now, Lang::Zh), "<1分钟");
        assert_eq!(format_hud_reset_from(at_30s, now, Lang::En), "<1m");
        assert_eq!(format_hud_reset_from(at_15m, now, Lang::Zh), "15分钟后");
        assert_eq!(format_hud_reset_from(at_15m, now, Lang::En), "in 15m");
        assert_eq!(format_hud_reset_from(at_3h, now, Lang::Zh), "3小时后");
        assert_eq!(format_hud_reset_from(at_3h, now, Lang::En), "in 3h");
        assert_eq!(format_hud_reset_from(at_4h11m, now, Lang::Zh), "4h11m后");
        assert_eq!(format_hud_reset_from(at_4h11m, now, Lang::En), "in 4h11m");
        assert_eq!(format_hud_reset_from(at_2d, now, Lang::Zh), "2天后");
        assert_eq!(format_hud_reset_from(at_2d, now, Lang::En), "in 2d");
        assert_eq!(format_hud_reset_from(at_5d12h, now, Lang::Zh), "5天12h后");
        assert_eq!(format_hud_reset_from(at_5d12h, now, Lang::En), "in 5d12h");

        assert_eq!(format_hud_reset_fallback("4h11m", Lang::Zh), "4h11m后");
        assert_eq!(format_hud_reset_fallback("4h11m", Lang::En), "in 4h11m");
        assert_eq!(format_hud_reset_fallback("即将刷新", Lang::En), "Soon");
        assert_eq!(format_hud_reset_fallback("  ", Lang::Zh), "");

        let q = QuotaStatus {
            available: true,
            gemini_5h: Some(0.7),
            gemini_5h_reset_at: Some(at_4h11m),
            gemini_weekly: Some(0.8),
            gemini_weekly_reset_at: Some(at_5d12h),
            third_party_5h: Some(0.5),
            third_party_5h_reset_at: Some(at_3h),
            third_party_weekly: Some(0.6),
            third_party_weekly_reset_at: Some(at_2d),
            ..Default::default()
        };
        let pg = q.resolve_primary("gemini").unwrap();
        assert!(!pg.is_third_party);
        assert_eq!(pg.secondary_reset_at, Some(at_5d12h));

        let p3 = q.resolve_primary("claude").unwrap();
        assert!(p3.is_third_party);
        assert_eq!(p3.secondary_reset_at, Some(at_2d));

        let q_3p_wk = QuotaStatus {
            available: true,
            gemini_5h: Some(0.7),
            gemini_5h_reset_at: Some(at_4h11m),
            third_party_weekly: Some(0.6),
            third_party_weekly_reset_at: Some(at_2d),
            ..Default::default()
        };
        let p3w = q_3p_wk.resolve_primary("gpt").unwrap();
        assert!(p3w.is_third_party);
        assert_eq!(p3w.secondary_label, "G5h");
        assert_eq!(p3w.secondary_reset_at, Some(at_4h11m));

        let q_gem_wk = QuotaStatus {
            available: true,
            gemini_weekly: Some(0.8),
            gemini_weekly_reset_at: Some(at_5d12h),
            third_party_5h: Some(0.5),
            third_party_5h_reset_at: Some(at_3h),
            ..Default::default()
        };
        let pgw = q_gem_wk.resolve_primary("gemini").unwrap();
        assert!(!pgw.is_third_party);
        assert_eq!(pgw.secondary_label, "3P");
        assert_eq!(pgw.secondary_reset_at, Some(at_3h));

        let q_fb_5h = QuotaStatus {
            available: true,
            third_party_5h: Some(0.5),
            third_party_5h_reset_at: Some(at_3h),
            third_party_weekly: Some(0.6),
            third_party_weekly_reset_at: Some(at_2d),
            ..Default::default()
        };
        let pfb5 = q_fb_5h.resolve_primary("gemini").unwrap();
        assert!(pfb5.is_third_party);
        assert_eq!(pfb5.secondary_reset_at, Some(at_2d));

        let q_fb_wk = QuotaStatus {
            available: true,
            third_party_weekly: Some(0.6),
            third_party_weekly_reset_at: Some(at_2d),
            ..Default::default()
        };
        let pfbw = q_fb_wk.resolve_primary("gemini").unwrap();
        assert!(pfbw.is_third_party);
        assert_eq!(pfbw.secondary_label, "");
        assert_eq!(pfbw.secondary_reset_at, None);
    }
}
