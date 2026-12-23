pub mod grammar;
pub mod postprocess;
pub mod rules;

use crate::dialogue::grammar::{
    ChoiceDef, CompiledChoice, ExpansionCtx, GrammarRequest, compile_and_validate_grammar,
};
use crate::dialogue::postprocess::{AttentionBudget, normalize_punctuation};
use crate::dialogue::rules::{Rule, RuleMatcherState};
use crate::i18n::{Lang, infer_corpus_lang};
use crate::pack_source::PackSource;
use crate::state::{Expression, FactBag};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rand::thread_rng;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Deserialize)]
pub struct CorpusFile {
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub grammar: HashMap<String, Vec<ChoiceDef>>,
}

#[derive(Debug, Clone)]
pub struct CompiledCorpus {
    pub rules: Vec<Rule>,
    pub grammar: HashMap<String, Vec<CompiledChoice>>,
}

impl CorpusFile {
    pub fn compile(self) -> Result<CompiledCorpus, String> {
        let entries: Vec<&str> = self.rules.iter().map(|r| r.entry.as_str()).collect();
        let grammar = compile_and_validate_grammar(&entries, &self.grammar)?;
        Ok(CompiledCorpus {
            rules: self.rules,
            grammar,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechGesture {
    EarFlick,
    TailSwish,
    AttentionHop,
    SoftNod,
}

pub fn classify_speech_gesture(
    event_kind: &str,
    topic: &str,
    mood: Option<&str>,
    expr: Option<Expression>,
) -> Option<SpeechGesture> {
    match event_kind {
        "WaitingUserInput"
        | "StepError"
        | "SidePeekFound"
        | "WindowDrop"
        | "WindowShake"
        | "RunWallBonk" => return Some(SpeechGesture::AttentionHop),
        "UserHeadpat" | "PokeCoax" | "Sleep" | "AppQuit" => {
            return Some(SpeechGesture::SoftNod);
        }
        "TailPoke" | "QuotaRefreshed" | "TurnDoneBig" => {
            return Some(SpeechGesture::TailSwish);
        }
        _ => {}
    }
    if topic.contains("error") || topic.contains("alert") {
        return Some(SpeechGesture::AttentionHop);
    }
    match mood {
        Some("jitome" | "tsun" | "wry" | "cool") => return Some(SpeechGesture::EarFlick),
        Some("playful" | "smug" | "cat") => return Some(SpeechGesture::TailSwish),
        Some("keen") => return Some(SpeechGesture::SoftNod),
        _ => {}
    }
    match expr {
        Some(
            Expression::Surprised
            | Expression::Serious
            | Expression::Redhot
            | Expression::Dizzy,
        ) => Some(SpeechGesture::AttentionHop),
        Some(Expression::Jitome | Expression::Pout | Expression::Aggrieved) => {
            Some(SpeechGesture::EarFlick)
        }
        Some(Expression::WinkLaugh | Expression::Starry | Expression::Smug) => {
            Some(SpeechGesture::TailSwish)
        }
        Some(
            Expression::Shy
            | Expression::Calm
            | Expression::Smile
            | Expression::Coaxed
            | Expression::Drowsy,
        ) => Some(SpeechGesture::SoftNod),
        None => None,
    }
}

#[derive(Debug, Clone)]
pub struct Utterance {
    pub text: String,
    pub expression: Option<Expression>,
    pub topic: String,
    pub mood: Option<String>,
}

enum CorpusOrigin {
    File(PathBuf),
    ZipEntry { zip_path: PathBuf, entry: String },
}

impl CorpusOrigin {
    fn watch_path(&self) -> &Path {
        match self {
            Self::File(p) => p,
            Self::ZipEntry { zip_path, .. } => zip_path,
        }
    }

    fn display_label(&self) -> String {
        match self {
            Self::File(p) => p.display().to_string(),
            Self::ZipEntry { zip_path, entry } => format!("{}!/{}", zip_path.display(), entry),
        }
    }
}

pub struct DialogueEngine {
    corpus: CompiledCorpus,
    matcher_state: RuleMatcherState,
    budget: AttentionBudget,
    recent_templates: VecDeque<String>,
    origin: CorpusOrigin,
    lang: Lang,
    dirty_flag: Arc<Mutex<bool>>,
    _watcher: Option<RecommendedWatcher>,
}

#[derive(Debug, Clone)]
pub struct PendingUtterance {
    pub utterance: Utterance,
    rule: crate::dialogue::rules::Rule,
    used_templates: Vec<String>,
    bypass_budget: bool,
}

pub fn fallback_event_chain(event_kind: &str) -> &'static [&'static str] {
    match event_kind {
        "TurnDoneBig" => &["AgyTurnDone", "Stop"],
        "AgyTurnDone" => &["Stop"],
        "PokeSurprised" | "PokeAnnoyed" | "PokePuffed" | "PokeRedhot" | "PokeSulk"
        | "PokeCoax" => &["UserClick"],
        "PetShaken" => &["WindowShake"],
        "RunWallBonk" => &["WindowShake"],
        _ => &[],
    }
}

impl DialogueEngine {
    #[cfg(test)]
    pub fn load(path: &Path) -> Result<Self, String> {
        let origin = CorpusOrigin::File(path.to_path_buf());
        let lang = infer_corpus_lang(&origin.display_label(), Lang::Zh);
        Self::from_origin(origin, lang)
    }

    #[allow(dead_code)]
    pub fn load_from_pack(
        pack: &PackSource,
        pack_dialogue_rel: Option<&str>,
        external_override: Option<&Path>,
        fallback_path: &Path,
    ) -> Result<Self, String> {
        Self::load_from_pack_for_lang(pack, pack_dialogue_rel, external_override, fallback_path, Lang::Zh)
    }

    pub fn load_from_pack_for_lang(
        pack: &PackSource,
        pack_dialogue_rel: Option<&str>,
        external_override: Option<&Path>,
        fallback_path: &Path,
        lang: Lang,
    ) -> Result<Self, String> {
        Self::load_from_pack_for_lang_with_candidates(
            pack,
            pack_dialogue_rel,
            &[],
            external_override,
            fallback_path,
            lang,
        )
    }

    pub fn load_from_pack_for_lang_with_candidates(
        pack: &PackSource,
        pack_dialogue_rel: Option<&str>,
        extra_candidates: &[String],
        external_override: Option<&Path>,
        fallback_path: &Path,
        lang: Lang,
    ) -> Result<Self, String> {
        if let Some(ext) = external_override {
            if ext.exists() {
                let origin = CorpusOrigin::File(ext.to_path_buf());
                let resolved = infer_corpus_lang(&origin.display_label(), lang);
                return Self::from_origin(origin, resolved);
            }
        }
        let chosen_rel = pack_dialogue_rel
            .filter(|rel| pack.exists(rel))
            .map(str::to_string)
            .or_else(|| {
                extra_candidates
                    .iter()
                    .find(|rel| pack.exists(rel))
                    .cloned()
            });

        if let Some(rel) = chosen_rel {
            let origin = match pack {
                PackSource::Directory(dir) => CorpusOrigin::File(dir.join(&rel)),
                PackSource::Zip { path, .. } => CorpusOrigin::ZipEntry {
                    zip_path: path.clone(),
                    entry: rel.clone(),
                },
            };
            let resolved = infer_corpus_lang(&rel, lang);
            return Self::from_origin(origin, resolved);
        }

        let origin = CorpusOrigin::File(fallback_path.to_path_buf());
        let resolved = infer_corpus_lang(&origin.display_label(), lang);
        Self::from_origin(origin, resolved)
    }

    fn from_origin(origin: CorpusOrigin, lang: Lang) -> Result<Self, String> {
        let corpus = load_corpus_origin(&origin)?;
        let dirty_flag = Arc::new(Mutex::new(false));
        let watcher = start_hot_reload_watcher(origin.watch_path(), Arc::clone(&dirty_flag));

        Ok(Self {
            corpus,
            matcher_state: RuleMatcherState::default(),
            budget: AttentionBudget::new(),
            recent_templates: VecDeque::with_capacity(180),
            origin,
            lang,
            dirty_flag,
            _watcher: watcher,
        })
    }

    pub fn reload_if_changed(&mut self) -> bool {
        let dirty = {
            let Ok(mut g) = self.dirty_flag.lock() else {
                return false;
            };
            let was = *g;
            *g = false;
            was
        };
        if !dirty {
            return false;
        }
        self.force_reload()
    }

    pub fn force_reload(&mut self) -> bool {
        match load_corpus_origin(&self.origin) {
            Ok(new_corpus) => {
                self.corpus = new_corpus;
                tracing::info!(
                    "Hot-reloaded dialogue corpus from {}",
                    self.origin.display_label()
                );
                true
            }
            Err(err) => {
                tracing::warn!("Dialogue reload failed (keeping existing corpus): {err}");
                false
            }
        }
    }

    #[cfg(test)]
    pub fn generate(&mut self, bag: &FactBag, force_user: bool) -> Option<Utterance> {
        self.generate_at(bag, force_user, Instant::now())
    }

    #[cfg(test)]
    pub fn generate_at(
        &mut self,
        bag: &FactBag,
        force_user: bool,
        now: Instant,
    ) -> Option<Utterance> {
        let pending = self.prepare_at(bag, force_user, now)?;
        let out = pending.utterance.clone();
        self.commit_utterance(&pending, now);
        Some(out)
    }

    /// Selects and expands an utterance WITHOUT consuming attention budget, template history, or cooldowns.
    /// Call `commit_utterance` only once the bubble is actually displayed to the user.
    pub fn prepare_at(
        &mut self,
        bag: &FactBag,
        force_user: bool,
        now: Instant,
    ) -> Option<PendingUtterance> {
        if let Some(p) = self.prepare_single_bag(bag, force_user, now) {
            return Some(p);
        }
        if let Some(ev) = bag.get_str("event_kind") {
            for fb in fallback_event_chain(ev) {
                let mut fb_bag = bag.clone();
                fb_bag.scalars.insert("event_kind".into(), (*fb).to_string());
                if let Some(p) = self.prepare_single_bag(&fb_bag, force_user, now) {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn has_rule_for(&self, bag: &FactBag) -> bool {
        if rules::has_matching_rule(&self.corpus.rules, bag) {
            return true;
        }
        if let Some(ev) = bag.get_str("event_kind") {
            for fb in fallback_event_chain(ev) {
                let mut fb_bag = bag.clone();
                fb_bag.scalars.insert("event_kind".into(), (*fb).to_string());
                if rules::has_matching_rule(&self.corpus.rules, &fb_bag) {
                    return true;
                }
            }
        }
        false
    }

    pub fn commit_utterance(&mut self, pending: &PendingUtterance, now: Instant) {
        self.budget
            .commit(&pending.utterance.text, pending.bypass_budget, now);
        for tpl in &pending.used_templates {
            if self.recent_templates.len() >= 180 {
                self.recent_templates.pop_front();
            }
            self.recent_templates.push_back(tpl.clone());
        }
        self.matcher_state.record_fired(&pending.rule, now);
    }

    fn prepare_single_bag(
        &mut self,
        bag: &FactBag,
        force_user: bool,
        now: Instant,
    ) -> Option<PendingUtterance> {
        let mut rng = thread_rng();

        let rule = self
            .matcher_state
            .select_rule(&self.corpus.rules, bag, now, &mut rng)?
            .clone();

        let bypass = force_user || rule.bypass_budget;
        if !self.budget.can_afford(bypass, now) {
            return None;
        }

        let mut history_counts: HashMap<String, usize> = HashMap::new();
        for tpl in &self.recent_templates {
            *history_counts.entry(tpl.clone()).or_insert(0) += 1;
        }

        let req = GrammarRequest::from_fact_bag_for_lang(bag, self.lang);
        let mut chosen_text: Option<String> = None;
        let mut chosen_mood: Option<String> = None;
        let mut chosen_templates: Vec<String> = Vec::new();
        let mut prefix_collision_fallback: Option<(String, Option<String>, Vec<String>)> = None;
        let mut least_recent_fallback: Option<(String, Option<String>, Vec<String>, usize)> = None;
        let prefix_chars = if self.lang == Lang::En { 10 } else { 5 };

        // Roll up to 24 candidates with cross-turn recency damping + prefix anti-repetition
        for _ in 0..24 {
            let mut ctx =
                ExpansionCtx::new_with_history(&self.corpus.grammar, &req, &history_counts, &mut rng);
            let Some(raw) = ctx.expand_symbol_opt(&rule.entry, 0) else {
                continue;
            };
            let clean = normalize_punctuation(&raw, self.lang);
            if clean.is_empty() {
                continue;
            }
            if !self.budget.is_recent(&clean) {
                if !self.budget.shares_recent_prefix(&clean, 6, prefix_chars) {
                    chosen_text = Some(clean);
                    chosen_mood = ctx.last_mood;
                    chosen_templates = ctx.used_templates.into_iter().collect();
                    break;
                }
                if prefix_collision_fallback.is_none() {
                    prefix_collision_fallback =
                        Some((clean, ctx.last_mood, ctx.used_templates.into_iter().collect()));
                }
                continue;
            }
            if bypass {
                let rank = self.budget.recency_rank(&clean).unwrap_or(0);
                let replace = least_recent_fallback
                    .as_ref()
                    .map(|(_, _, _, best_rank)| rank < *best_rank)
                    .unwrap_or(true);
                if replace {
                    least_recent_fallback =
                        Some((clean, ctx.last_mood, ctx.used_templates.into_iter().collect(), rank));
                }
            }
        }

        let (text, mood, tpls) = if let Some(t) = chosen_text {
            (t, chosen_mood, chosen_templates)
        } else if let Some((t, m, used)) = prefix_collision_fallback {
            (t, m, used)
        } else if let Some((t, m, used, _)) = least_recent_fallback {
            (t, m, used)
        } else {
            return None;
        };

        let expression = rule
            .expression
            .as_deref()
            .and_then(Expression::from_name);

        Some(PendingUtterance {
            utterance: Utterance {
                text,
                expression,
                topic: rule.topic.clone(),
                mood,
            },
            rule,
            used_templates: tpls,
            bypass_budget: bypass,
        })
    }
}

fn load_corpus_origin(origin: &CorpusOrigin) -> Result<CompiledCorpus, String> {
    match origin {
        CorpusOrigin::File(path) => load_corpus_file(path),
        CorpusOrigin::ZipEntry { zip_path, entry } => {
            let pack = PackSource::open(zip_path)?;
            let raw = pack.read_to_string(entry)?;
            let parsed = toml::from_str::<CorpusFile>(&raw)
                .map_err(|e| format!("parse dialogue {}!/{}: {e}", zip_path.display(), entry))?;
            parsed
                .compile()
                .map_err(|e| format!("validate dialogue {}!/{}: {e}", zip_path.display(), entry))
        }
    }
}

pub fn load_corpus_file(path: &Path) -> Result<CompiledCorpus, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("read dialogue {}: {e}", path.display()))?;
    let parsed = toml::from_str::<CorpusFile>(&raw)
        .map_err(|e| format!("parse dialogue {}: {e}", path.display()))?;
    parsed
        .compile()
        .map_err(|e| format!("validate dialogue {}: {e}", path.display()))
}

fn start_hot_reload_watcher(
    path: &Path,
    dirty_flag: Arc<Mutex<bool>>,
) -> Option<RecommendedWatcher> {
    let target_name = path.file_name().map(|n| n.to_os_string());
    let watch_dir = path.parent()?.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_)) {
                let matches = target_name
                    .as_ref()
                    .map(|name| ev.paths.iter().any(|p| p.file_name() == Some(name.as_os_str())))
                    .unwrap_or(true);
                if matches {
                    if let Ok(mut g) = dirty_flag.lock() {
                        *g = true;
                    }
                }
            }
        }
    })
    .ok()?;
    watcher.watch(&watch_dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::FactAggregator;

    #[test]
    fn all_shipped_dialogue_corpora_compile_and_pass_static_validation() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue");
        for name in [
            "zh_cn_hakimi.toml",
            "en_hakimi.toml",
            "zh_cn_wuning.toml",
            "en_wuning.toml",
        ] {
            let path = dir.join(name);
            let raw = fs::read_to_string(&path).expect("read dialogue corpus");
            assert!(
                !raw.contains("tags = [\"act:"),
                "{name} must not contain stage-direction act:* tags"
            );
            let compiled = load_corpus_file(&path)
                .unwrap_or_else(|e| panic!("{name} failed AST compile/validation: {e}"));
            assert!(!compiled.rules.is_empty(), "{name} should have rules");
            assert!(!compiled.grammar.is_empty(), "{name} should have grammar");

            let mut engine = DialogueEngine::load(&path).expect("load engine");
            let bag = FactAggregator::new().snapshot("UserClick");
            for _ in 0..8 {
                let utt = engine.generate(&bag, true).expect("generate click line");
                for banned in ["(swishes", "（脚尖", "（尾巴", "（轻压"] {
                    assert!(
                        !utt.text.contains(banned),
                        "{name} emitted action description {banned:?}: {}",
                        utt.text
                    );
                }
            }
        }
    }

    #[test]
    fn utterance_captures_mood_and_maps_speech_gestures() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let mut engine = DialogueEngine::load(&path).expect("load zh_cn_hakimi.toml");
        let bag = FactAggregator::new().snapshot("UserClick");
        let mut saw_mood = false;
        for _ in 0..10 {
            if let Some(utt) = engine.generate(&bag, true) {
                if utt.mood.is_some() {
                    saw_mood = true;
                    break;
                }
            }
        }
        assert!(saw_mood, "expected at least one generated UserClick utterance to capture [mood=...]");

        assert_eq!(
            classify_speech_gesture("WaitingUserInput", "ui", None, None),
            Some(SpeechGesture::AttentionHop)
        );
        assert_eq!(
            classify_speech_gesture("UserClick", "click", Some("jitome"), None),
            Some(SpeechGesture::EarFlick)
        );
        assert_eq!(
            classify_speech_gesture("UserClick", "click", Some("playful"), None),
            Some(SpeechGesture::TailSwish)
        );
        assert_eq!(
            classify_speech_gesture("UserHeadpat", "pat", None, None),
            Some(SpeechGesture::SoftNod)
        );
        assert_eq!(
            classify_speech_gesture("IdleTick", "idle", None, Some(Expression::Calm)),
            Some(SpeechGesture::SoftNod)
        );
        assert_eq!(
            classify_speech_gesture("IdleTick", "error_alert", None, None),
            Some(SpeechGesture::AttentionHop)
        );
    }

    #[test]
    fn dialogue_anti_echo_and_variety() {
        use std::collections::HashSet;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let mut engine = DialogueEngine::load(&path).expect("zh_cn_hakimi.toml must load cleanly");

        let mut agg = FactAggregator::new();
        agg.lang_stack = "rust".into();
        agg.model_short = "Hydrogen".into();
        agg.session_title = "桌面宠物优化".into();
        agg.focus_summary = "优化动画与语料".into();
        agg.tool_summary = "执行单元测试中".into();
        agg.active_step = "扩展表情差分".into();
        agg.step_done = 3;
        agg.step_total = 7;

        let mut t = Instant::now();
        for (ev, rolls, min_unique, step_secs) in [
            ("UserClick", 14usize, 10usize, 0u64),
            ("UserHeadpat", 12, 8, 0),
            ("IdleTick", 14, 10, 30),
            ("PreToolUse", 16, 11, 20),
        ] {
            let bag = agg.snapshot(ev);
            let mut seen = HashSet::new();
            let mut prev = String::new();
            for _ in 0..rolls {
                let u = engine
                    .generate_at(&bag, true, t)
                    .unwrap_or_else(|| panic!("{ev} must reply"));
                assert_ne!(u.text, prev, "{ev} repeated consecutively: {}", u.text);
                prev = u.text.clone();
                seen.insert(u.text);
                t += std::time::Duration::from_secs(step_secs);
            }
            assert!(
                seen.len() >= min_unique,
                "Expected >={min_unique} unique {ev} utterances in {rolls} rolls, got {}: {:?}",
                seen.len(),
                seen
            );
            t += std::time::Duration::from_secs(60);
        }

        for ev in [
            "SessionSwitched",
            "WaitingUserInput",
            "StepError",
            "PlanToExec",
            "PlanToReview",
            "StepProgress",
            "FocusUpdated",
            "ToolActivity",
            "QuotaRefreshed",
        ] {
            let bag = agg.snapshot(ev);
            let mut seen = HashSet::new();
            let mut prev = String::new();
            for _ in 0..6 {
                let u = engine
                    .generate_at(&bag, true, t)
                    .unwrap_or_else(|| panic!("{ev} must generate reply"));
                assert_ne!(u.text, prev, "{ev} repeated consecutively: {}", u.text);
                prev = u.text.clone();
                seen.insert(u.text);
                t += std::time::Duration::from_secs(60);
            }
            assert!(
                seen.len() >= 4,
                "Expected >=4 distinct lines for {ev}, got {}",
                seen.len()
            );
        }
    }

    #[test]
    fn hud_hidden_telemetry_reports_match_normal_frequency_without_override() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let mut engine = DialogueEngine::load(&path).expect("zh_cn_hakimi.toml must load cleanly");

        let mut agg = FactAggregator::new();
        agg.has_ctx_data = true;
        agg.has_quota_data = true;
        agg.model_short = "Hydrogen".into();
        agg.total_prompt_k = 318;
        agg.ctx_pct = 0.32;
        agg.cache_hit_pct = 0.99;
        agg.quota_pct = Some(0.45);
        agg.quota_reset = "3h36m".into();
        agg.quota_weekly_pct = Some(0.86);

        // When HUD is visible (`hud_hidden = false`), telemetry-only report lines must not fire
        agg.hud_hidden = false;
        let visible_bag = agg.snapshot("UserClick");
        for _ in 0..25 {
            let u = engine.generate(&visible_bag, true).expect("UserClick must reply");
            assert!(
                !u.text.contains("318K") && !u.text.contains("3h36m"),
                "HUD-hidden report fired while HUD was visible: {}",
                u.text
            );
        }

        // When HUD is hidden (`hud_hidden = true`), reports appear naturally mixed with ordinary lines
        agg.hud_hidden = true;
        let hidden_bag = agg.snapshot("UserClick");
        let mut report_hits = 0usize;
        for _ in 0..40 {
            let u = engine.generate(&hidden_bag, true).expect("UserClick must reply");
            if u.text.contains("Hydrogen")
                || u.text.contains("318K")
                || u.text.contains("32%")
                || u.text.contains("45%")
                || u.text.contains("3h36m")
            {
                report_hits += 1;
            }
        }
        assert!(
            (1..40).contains(&report_hits),
            "Expected HUD-hidden broadcast to mix with ordinary lines in 40 rolls (1..40), got {report_hits}"
        );
    }

    #[test]
    fn dialogue_engine_loads_and_reloads_from_zip_pack() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_dlg_zip_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("dialogue")).unwrap();

        let corpus_v1 = r#"
[[rules]]
id = "zip_v1"
topic = "test_v1"
cooldown_secs = 0.0
weight = 10.0
entry = "entry_v1"
bypass_budget = true
predicates = [
  { key = "event_kind", op = "eq", value = "UserClick" },
]

[grammar]
entry_v1 = ["来自ZIP的第一版台词"]
"#;
        fs::write(dir.join("dialogue").join("custom.toml"), corpus_v1).unwrap();
        let zip_path = dir.with_extension("zip");
        crate::pack_source::write_dir_to_zip(&dir, &zip_path).unwrap();

        let pack = PackSource::open(&zip_path).unwrap();
        let mut engine = DialogueEngine::load_from_pack(
            &pack,
            Some("dialogue/custom.toml"),
            None,
            Path::new("nonexistent"),
        )
        .unwrap();

        let agg = FactAggregator::new();
        let bag = agg.snapshot("UserClick");
        let u1 = engine.generate(&bag, true).unwrap();
        assert_eq!(u1.text, "来自ZIP的第一版台词");

        let corpus_v2 = r#"
[[rules]]
id = "zip_v2"
topic = "test_v2"
cooldown_secs = 0.0
weight = 10.0
entry = "entry_v2"
bypass_budget = true
predicates = [
  { key = "event_kind", op = "eq", value = "UserClick" },
]

[grammar]
entry_v2 = ["热重载ZIP的第二版台词"]
"#;
        fs::write(dir.join("dialogue").join("custom.toml"), corpus_v2).unwrap();
        crate::pack_source::write_dir_to_zip(&dir, &zip_path).unwrap();
        assert!(engine.force_reload());
        let u2 = engine.generate(&bag, true).unwrap();
        assert_eq!(u2.text, "热重载ZIP的第二版台词");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&zip_path);
    }

    #[test]
    fn shipped_corpora_preserve_distinct_voices_and_settings_events() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue");
        let zh_wuning_raw =
            fs::read_to_string(root.join("zh_cn_wuning.toml")).expect("zh_cn_wuning.toml exists");
        for forbidden in ["喵", "哈基米", "杰米奈", "大豆包"] {
            assert!(
                !zh_wuning_raw.contains(forbidden),
                "zh_cn_wuning.toml must not contain '{forbidden}'"
            );
        }

        let mut zh_hakimi = DialogueEngine::load(&root.join("zh_cn_hakimi.toml")).expect("zh_hakimi");
        let mut zh_wuning = DialogueEngine::load(&root.join("zh_cn_wuning.toml")).expect("zh_wuning");
        let mut en_hakimi = DialogueEngine::load(&root.join("en_hakimi.toml")).expect("en_hakimi");
        let mut en_wuning = DialogueEngine::load(&root.join("en_wuning.toml")).expect("en_wuning");

        let mut agg = FactAggregator::new();
        agg.lang_stack = "rust".into();
        agg.project_name = "SilverCase".into();
        agg.model_short = "Hydrogen".into();
        agg.active_step = "Inspect alibi".into();
        agg.step_done = 2;
        agg.step_total = 5;
        agg.error_streak = 3;
        agg.recent_error = "cannot borrow as mutable".into();

        let events = [
            "SessionStart",
            "PreToolUse",
            "PostToolUse",
            "Stop",
            "UserClick",
            "UserHeadpat",
            "UserDrag",
            "WindowShake",
            "StayPutOn",
            "StayPutOff",
            "FocusAgyOk",
            "FocusAgyMissing",
            "AlwaysOnTopOn",
            "AlwaysOnTopOff",
            "PerchOn",
            "PerchOff",
            "FollowActiveOn",
            "FollowActiveOff",
            "DialogueReloaded",
        ];

        for ev in events {
            let bag = agg.snapshot(ev);
            let zh_h = zh_hakimi
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("zh hakimi missing {ev}"));
            let zh_w = zh_wuning
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("zh wuning missing {ev}"));
            assert!(!zh_h.text.is_empty(), "zh hakimi empty for {ev}");
            assert!(!zh_w.text.is_empty(), "zh wuning empty for {ev}");
            assert!(!zh_h.text.contains('`'), "backtick in zh hakimi {ev}: {}", zh_h.text);
            assert!(!zh_w.text.contains('`'), "backtick in zh wuning {ev}: {}", zh_w.text);
            assert_ne!(zh_h.text, zh_w.text, "zh packs should sound distinct for {ev}");
            for forbidden in ["喵", "哈基米", "杰米奈", "大豆包"] {
                assert!(
                    !zh_w.text.contains(forbidden),
                    "zh wuning {ev} leaked forbidden word '{forbidden}': {}",
                    zh_w.text
                );
            }

            let en_h = en_hakimi
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("en hakimi missing {ev}"));
            let en_w = en_wuning
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("en wuning missing {ev}"));
            assert!(!en_h.text.is_empty(), "en hakimi empty for {ev}");
            assert!(!en_w.text.is_empty(), "en wuning empty for {ev}");
            assert!(!en_h.text.contains('`'), "backtick in en hakimi {ev}: {}", en_h.text);
            assert!(!en_w.text.contains('`'), "backtick in en wuning {ev}: {}", en_w.text);
            assert_ne!(en_h.text, en_w.text, "en packs should sound distinct for {ev}");
            let en_w_lower = en_w.text.to_ascii_lowercase();
            assert!(!en_w_lower.contains("nya"), "en wuning {ev} leaked 'nya': {}", en_w.text);
            assert!(
                !en_w_lower.contains("hakimi"),
                "en wuning {ev} leaked 'hakimi': {}",
                en_w.text
            );
        }
    }

    #[test]
    fn expanded_state_aware_events_generate_valid_zh_and_en_lines() {
        let zh_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let en_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("en_hakimi.toml");
        let mut zh = DialogueEngine::load(&zh_path).expect("zh corpus");
        let mut en = DialogueEngine::load(&en_path).expect("en corpus");

        let mut agg = FactAggregator::new();
        agg.ctx_pct = 0.85;
        agg.turn_tool_count = 8;
        agg.active_sessions = 4;
        agg.subagent_count = 3;
        agg.quota_pct = Some(0.08);
        agg.quota_reset = "12m".into();
        agg.model_short = "Hydrogen".into();
        agg.tool_category = "writing".into();
        agg.session_started_at = Instant::now() - std::time::Duration::from_secs(7200);

        let events = [
            "ToolDrawing",
            "SubagentStart",
            "SubagentMany",
            "ContextCompact",
            "ContextHigh",
            "TurnDoneBig",
            "MultiSessionBusy",
            "MultiSessionSwamped",
            "LongRun",
            "ModelRivalClaude",
            "ModelRivalGpt",
            "ModelBackGemini",
            "QuotaLow",
            "QuotaCritical",
            "QuotaEmpty",
            "QuotaResetSoon",
            "PokeSurprised",
            "PokeAnnoyed",
            "PokePuffed",
            "PokeRedhot",
            "PokeSulk",
            "PokeCoax",
            "PetShaken",
            "LongSession",
            "FridayEvening",
            "SessionStart",
            "IdleTick",
            "SidePeekAttach",
            "SidePeekFound",
            "SidePeekIdle",
            "RunWallBonk",
            "AppQuit",
        ];

        for ev in events {
            let bag = agg.snapshot(ev);
            let zu = zh
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("zh missing reply for {ev}"));
            let eu = en
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("en missing reply for {ev}"));
            assert!(!zu.text.trim().is_empty(), "empty zh for {ev}");
            assert!(!eu.text.trim().is_empty(), "empty en for {ev}");
            assert!(!zu.text.contains('`'), "backtick in zh {ev}: {}", zu.text);
            assert!(!eu.text.contains('`'), "backtick in en {ev}: {}", eu.text);
            assert!(
                !zu.text.contains('#') && !zu.text.contains("${"),
                "unexpanded token in zh {ev}: {}",
                zu.text
            );
            assert!(
                !eu.text.contains('#') && !eu.text.contains("${"),
                "unexpanded token in en {ev}: {}",
                eu.text
            );
            assert!(
                eu.text.chars().all(|c| c.is_ascii() || c == '—'),
                "non-ASCII char in en {ev}: {}",
                eu.text
            );
        }
    }

    #[test]
    fn prepare_at_is_non_mutating_and_wuning_fallback_chain_resolves() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let zh_path = root.join("assets").join("dialogue").join("zh_cn_hakimi.toml");
        let mut eng = DialogueEngine::load(&zh_path).expect("zh corpus");
        let agg = FactAggregator::new();
        let bag = agg.snapshot("IdleTick");
        let now = Instant::now();

        let p1 = eng.prepare_at(&bag, false, now).expect("prepare 1");
        // Without commit_utterance, preparing again must not hit budget throttle
        let p2 = eng.prepare_at(&bag, false, now).expect("prepare 2 without commit");
        assert!(!p1.utterance.text.is_empty());
        assert!(!p2.utterance.text.is_empty());

        // Commit then verify Wuning pack resolves fallback events cleanly
        eng.commit_utterance(&p1, now);
        let wuning_src = PackSource::open(&root.join("assets/packs/wuning-silver-palace.zip"))
            .expect("open wuning zip");
        let manifest = crate::rig_schema::load_pack_manifest(&wuning_src).unwrap();
        let candidates = manifest.dialogue_candidates(Lang::Zh);
        let primary = manifest.dialogue_for(Lang::Zh);
        let mut wuning = DialogueEngine::load_from_pack_for_lang_with_candidates(
            &wuning_src,
            primary,
            &candidates,
            None,
            &root.join("assets/dialogue/zh_cn_hakimi.toml"),
            Lang::Zh,
        )
        .expect("load wuning dialogue");
        for ev in ["TurnDoneBig", "PokeSurprised"] {
            let wbag = agg.snapshot(ev);
            assert!(
                wuning.prepare_at(&wbag, true, now).is_some(),
                "wuning should resolve fallback chain for {ev}"
            );
        }

        // has_rule_for distinguishes throttled/on-cooldown rules from unmapped events
        let idle_bag = agg.snapshot("IdleTick");
        assert!(eng.has_rule_for(&idle_bag));
        let unmapped_bag = agg.snapshot("TotallyUnknownEventXYZ");
        assert!(!eng.has_rule_for(&unmapped_bag));

        // Reset clause formats imminent reset cleanly in Zh and En
        let mut reset_agg = FactAggregator::new();
        reset_agg.quota_pct = Some(0.10);
        reset_agg.quota_reset = "即将刷新".into();
        let zh_reset_out = eng.generate_at(
            &reset_agg.snapshot("QuotaLow"),
            true,
            now + std::time::Duration::from_secs(600),
        );
        if let Some(u) = zh_reset_out {
            assert!(!u.text.contains("即将刷新 后重置"), "broken Zh reset clause: {}", u.text);
        }
        let zh_req = GrammarRequest::from_fact_bag_for_lang(&reset_agg.snapshot("QuotaLow"), Lang::Zh);
        let en_req = GrammarRequest::from_fact_bag_for_lang(&reset_agg.snapshot("QuotaLow"), Lang::En);
        let mut rng = rand::thread_rng();
        let zh_clause = grammar::ExpansionCtx::new(&eng.corpus.grammar, &zh_req, &mut rng)
            .expand_symbol("reset_clause", 0);
        let en_clause = grammar::ExpansionCtx::new(&eng.corpus.grammar, &en_req, &mut rng)
            .expand_symbol("reset_clause", 0);
        assert_eq!(zh_clause, "（即将刷新）");
        assert_eq!(en_clause, " (resets soon)");
    }
}
