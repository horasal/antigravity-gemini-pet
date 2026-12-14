use crate::i18n::Lang;
use std::collections::VecDeque;
use std::time::Instant;

const ELLIPSIS_TOKEN: char = '\u{E001}';
const EMDASH_TOKEN: char = '\u{E002}';

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3000..=0x303F
            | 0xFF00..=0xFFEF
    )
}

fn is_zh_punct(c: char) -> bool {
    matches!(c, '，' | '。' | '！' | '？' | '、' | '：' | '；' | ',' | '!' | '?' | ';')
}

fn is_weak_sep(c: char) -> bool {
    matches!(c, '，' | ',' | '、' | '；' | ';')
}

fn is_terminal_punct(c: char) -> bool {
    matches!(c, '。' | '！' | '？' | '!' | '?')
}

/// Deterministic Chinese punctuation & spacing normalizer.
/// Cleans artifacts from optional empty CFG branches while protecting `……` and `——`.
pub fn normalize_zh_punctuation(input: &str) -> String {
    let masked = input
        .replace("……", &ELLIPSIS_TOKEN.to_string())
        .replace("——", &EMDASH_TOKEN.to_string());

    // Pass 1: collapse runs of ASCII spaces and drop spaces adjacent to CJK or Chinese punctuation
    let raw_chars: Vec<char> = masked.chars().collect();
    let mut spaced: Vec<char> = Vec::with_capacity(raw_chars.len());
    for (idx, &ch) in raw_chars.iter().enumerate() {
        if ch.is_ascii_whitespace() {
            let prev = spaced.last().copied();
            let next = raw_chars[idx + 1..]
                .iter()
                .copied()
                .find(|c| !c.is_ascii_whitespace());
            match (prev, next) {
                (None, _) | (_, None) => continue,
                (Some(p), Some(n)) => {
                    if p == ' ' {
                        continue;
                    }
                    // Keep space only when separating ASCII/identifier tokens from CJK or each other
                    let keep = (p.is_ascii_alphanumeric() || p == '`')
                        && (n.is_ascii_alphanumeric() || n == '`' || is_cjk(n))
                        || (is_cjk(p) && (n.is_ascii_alphanumeric() || n == '`'));
                    if keep && !is_zh_punct(p) && !is_zh_punct(n) {
                        spaced.push(' ');
                    }
                }
            }
        } else {
            spaced.push(ch);
        }
    }

    // Pass 2: punctuation state machine
    let mut clean: Vec<char> = Vec::with_capacity(spaced.len());
    for ch in spaced {
        // Strip leading weak separators or orphan terminal punctuation
        if clean.is_empty() && is_zh_punct(ch) {
            continue;
        }
        if let Some(&prev) = clean.last() {
            if is_weak_sep(prev) && is_weak_sep(ch) {
                continue;
            }
            if is_weak_sep(prev) && is_terminal_punct(ch) {
                clean.pop();
                clean.push(ch);
                continue;
            }
            if is_terminal_punct(prev) && is_weak_sep(ch) {
                continue;
            }
            if prev == ch && is_terminal_punct(ch) {
                continue;
            }
            if prev == ' ' && is_zh_punct(ch) {
                clean.pop();
            }
        }
        clean.push(ch);
    }

    // Trim trailing weak commas
    while clean.last().copied().map(is_weak_sep).unwrap_or(false) {
        clean.pop();
    }

    let joined: String = clean.into_iter().collect();
    joined
        .replace(ELLIPSIS_TOKEN, "……")
        .replace(EMDASH_TOKEN, "——")
}

/// Deterministic English punctuation & spacing normalizer.
/// Cleans artifacts from optional empty CFG branches while protecting `...` and `—`.
pub fn normalize_en_punctuation(input: &str) -> String {
    let masked = input
        .replace("...", &ELLIPSIS_TOKEN.to_string())
        .replace('—', &EMDASH_TOKEN.to_string());

    let raw_chars: Vec<char> = masked.chars().collect();
    let mut spaced: Vec<char> = Vec::with_capacity(raw_chars.len());
    for &ch in &raw_chars {
        if ch.is_ascii_whitespace() {
            if let Some(&prev) = spaced.last() {
                if prev != ' ' {
                    spaced.push(' ');
                }
            }
        } else {
            spaced.push(ch);
        }
    }
    while spaced.last() == Some(&' ') {
        spaced.pop();
    }

    let is_en_weak = |c: char| matches!(c, ',' | ';' | ':');
    let is_en_term = |c: char| matches!(c, '.' | '!' | '?');
    let is_en_punct = |c: char| is_en_weak(c) || is_en_term(c);

    let mut clean: Vec<char> = Vec::with_capacity(spaced.len());
    for ch in spaced {
        if clean.is_empty() && (is_en_punct(ch) || ch == ' ') {
            continue;
        }
        if ch == ' ' {
            clean.push(' ');
            continue;
        }
        // Drop space immediately before closing/trailing punctuation
        if is_en_punct(ch) && clean.last() == Some(&' ') {
            clean.pop();
        }
        if let Some(&prev) = clean.last() {
            if is_en_weak(prev) && is_en_weak(ch) {
                continue;
            }
            if is_en_weak(prev) && is_en_term(ch) {
                clean.pop();
                clean.push(ch);
                continue;
            }
            if is_en_term(prev) && is_en_weak(ch) {
                continue;
            }
            if prev == ch && (is_en_term(ch) || ch == '.') {
                continue;
            }
            // Ensure readable space after comma/bang/question/semicolon (never split file.ext or decimals with '.')
            let needs_space = matches!(prev, ',' | '!' | '?' | ';')
                || (prev == ':' && ch.is_ascii_alphabetic());
            if needs_space && (ch.is_ascii_alphanumeric() || matches!(ch, '(' | '\'' | '"')) {
                clean.push(' ');
            }
        }
        clean.push(ch);
    }

    while clean.last().copied().map(is_en_weak).unwrap_or(false) || clean.last() == Some(&' ') {
        clean.pop();
    }

    let joined: String = clean.into_iter().collect();
    joined
        .replace(ELLIPSIS_TOKEN, "...")
        .replace(EMDASH_TOKEN, "—")
}

pub fn normalize_punctuation(input: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => normalize_zh_punctuation(input),
        Lang::En => normalize_en_punctuation(input),
    }
}

fn normalize_prefix_key(s: &str, max_chars: usize) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !is_zh_punct(*c) && !matches!(c, '「' | '」' | '（' | '）' | '`' | '—' | '…'))
        .take(max_chars)
        .collect()
}

pub struct AttentionBudget {
    capacity: f32,
    tokens: f32,
    refill_per_sec: f32,
    last_refill: Instant,
    recent: VecDeque<String>,
    recent_cap: usize,
}

impl Default for AttentionBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl AttentionBudget {
    pub fn new() -> Self {
        Self {
            capacity: 3.0,
            tokens: 3.0,
            refill_per_sec: 0.08,
            last_refill: Instant::now(),
            recent: VecDeque::with_capacity(24),
            recent_cap: 24,
        }
    }

    fn refill_at(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_refill).as_secs_f32();
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        self.last_refill = now;
    }

    pub fn can_afford(&mut self, bypass_budget: bool, now: Instant) -> bool {
        self.refill_at(now);
        bypass_budget || self.tokens >= 1.0
    }

    pub fn is_recent(&self, utterance: &str) -> bool {
        let trimmed = utterance.trim();
        self.recent.iter().any(|r| r == trimmed)
    }

    /// Lower index = older (less recently spoken); `None` = not in recent window.
    pub fn recency_rank(&self, utterance: &str) -> Option<usize> {
        let trimmed = utterance.trim();
        self.recent.iter().rposition(|r| r == trimmed)
    }

    pub fn shares_recent_prefix(
        &self,
        utterance: &str,
        lookback: usize,
        prefix_chars: usize,
    ) -> bool {
        let key = normalize_prefix_key(utterance, prefix_chars);
        if key.chars().count() < prefix_chars {
            return false;
        }
        self.recent
            .iter()
            .rev()
            .take(lookback)
            .any(|r| normalize_prefix_key(r, prefix_chars) == key)
    }

    pub fn commit(&mut self, utterance: &str, bypass_budget: bool, now: Instant) {
        self.refill_at(now);
        if !bypass_budget {
            self.tokens = (self.tokens - 1.0).max(0.0);
        }
        let trimmed = utterance.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(pos) = self.recent.iter().position(|r| r == trimmed) {
            self.recent.remove(pos);
        }
        if self.recent.len() >= self.recent_cap {
            self.recent.pop_front();
        }
        self.recent.push_back(trimmed.to_string());
    }

    #[cfg(test)]
    pub fn try_consume_at(&mut self, utterance: &str, bypass_budget: bool, now: Instant) -> bool {
        if !self.can_afford(bypass_budget, now) {
            return false;
        }
        let trimmed = utterance.trim();
        if trimmed.is_empty() {
            return false;
        }
        if !bypass_budget && self.is_recent(trimmed) {
            return false;
        }
        self.commit(trimmed, bypass_budget, now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn normalizes_chinese_punctuation_and_protects_emdash_ellipsis() {
        assert_eq!(normalize_zh_punctuation("，  ，你好  世界  ，！"), "你好世界！");
        assert_eq!(
            normalize_zh_punctuation("嗯……   这个 main.rs 文件——  真是太棒了，，。"),
            "嗯……这个 main.rs 文件——真是太棒了。"
        );
        assert_eq!(normalize_zh_punctuation("，。测试，"), "测试");
    }

    #[test]
    fn normalizes_english_punctuation_and_preserves_word_spacing() {
        assert_eq!(
            normalize_en_punctuation(", ,   Hello   world , ! "),
            "Hello world!"
        );
        assert_eq!(
            normalize_en_punctuation("Hmm...   this main.rs file —  still broken ,."),
            "Hmm... this main.rs file — still broken."
        );
        assert_eq!(normalize_en_punctuation("Hey,ready now!next"), "Hey, ready now! next");
    }

    #[test]
    fn attention_budget_throttles_bursts_and_dedups_recent() {
        let mut budget = AttentionBudget::new();
        let t0 = Instant::now();
        assert!(budget.try_consume_at("A", false, t0));
        assert!(!budget.try_consume_at("A", false, t0)); // exact duplicate
        assert!(budget.try_consume_at("B", false, t0));
        assert!(budget.try_consume_at("C", false, t0));
        assert!(!budget.try_consume_at("D", false, t0)); // bucket empty (3 used)
        assert!(budget.try_consume_at("E", true, t0)); // user interaction bypasses budget

        // Refills at 0.08/sec -> after 15s, +1.2 tokens
        assert!(budget.try_consume_at("F", false, t0 + Duration::from_secs(15)));
    }
}
