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

#[derive(Debug, Clone)]
pub struct Utterance {
    pub text: String,
    pub expression: Option<Expression>,
    pub topic: String,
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
        if let Some(ext) = external_override {
            if ext.exists() {
                let origin = CorpusOrigin::File(ext.to_path_buf());
                let resolved = infer_corpus_lang(&origin.display_label(), lang);
                return Self::from_origin(origin, resolved);
            }
        }
        let chosen_rel = pack_dialogue_rel
            .filter(|rel| pack.exists(rel))
            .or_else(|| {
                if lang == Lang::En && pack.exists("dialogue/en_hakimi.toml") {
                    Some("dialogue/en_hakimi.toml")
                } else if pack.exists("dialogue/zh_cn_hakimi.toml") {
                    Some("dialogue/zh_cn_hakimi.toml")
                } else {
                    None
                }
            });

        if let Some(rel) = chosen_rel {
            let origin = match pack {
                PackSource::Directory(dir) => CorpusOrigin::File(dir.join(rel)),
                PackSource::Zip { path, .. } => CorpusOrigin::ZipEntry {
                    zip_path: path.clone(),
                    entry: rel.to_string(),
                },
            };
            let resolved = infer_corpus_lang(rel, lang);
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

    pub fn generate(&mut self, bag: &FactBag, force_user: bool) -> Option<Utterance> {
        self.generate_at(bag, force_user, Instant::now())
    }

    pub fn generate_at(
        &mut self,
        bag: &FactBag,
        force_user: bool,
        now: Instant,
    ) -> Option<Utterance> {
        self.reload_if_changed();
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
        let mut chosen_templates: Vec<String> = Vec::new();
        let mut prefix_collision_fallback: Option<(String, Vec<String>)> = None;
        let mut least_recent_fallback: Option<(String, Vec<String>, usize)> = None;
        let prefix_chars = if self.lang == Lang::En { 10 } else { 5 };

        // Roll up to 24 candidates with cross-turn recency damping + prefix anti-repetition
        for _ in 0..24 {
            let mut ctx =
                ExpansionCtx::new_with_history(&self.corpus.grammar, &req, &history_counts, &mut rng);
            let raw = ctx.expand_symbol(&rule.entry, 0);
            let clean = normalize_punctuation(&raw, self.lang);
            if clean.is_empty() {
                continue;
            }
            if !self.budget.is_recent(&clean) {
                if !self.budget.shares_recent_prefix(&clean, 6, prefix_chars) {
                    chosen_text = Some(clean);
                    chosen_templates = ctx.used_templates.into_iter().collect();
                    break;
                }
                if prefix_collision_fallback.is_none() {
                    prefix_collision_fallback =
                        Some((clean, ctx.used_templates.into_iter().collect()));
                }
                continue;
            }
            if bypass {
                let rank = self.budget.recency_rank(&clean).unwrap_or(0);
                let replace = least_recent_fallback
                    .as_ref()
                    .map(|(_, _, best_rank)| rank < *best_rank)
                    .unwrap_or(true);
                if replace {
                    least_recent_fallback =
                        Some((clean, ctx.used_templates.into_iter().collect(), rank));
                }
            }
        }

        let (text, tpls) = if let Some(t) = chosen_text {
            (t, chosen_templates)
        } else if let Some((t, used)) = prefix_collision_fallback {
            (t, used)
        } else if let Some((t, used, _)) = least_recent_fallback {
            (t, used)
        } else {
            return None;
        };

        self.budget.commit(&text, bypass, now);
        for tpl in tpls {
            if self.recent_templates.len() >= 180 {
                self.recent_templates.pop_front();
            }
            self.recent_templates.push_back(tpl);
        }

        self.matcher_state.record_fired(&rule, now);
        let expression = rule
            .expression
            .as_deref()
            .and_then(Expression::from_name);

        Some(Utterance {
            text,
            expression,
            topic: rule.topic,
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
    fn loads_zh_cn_hakimi_corpus_and_generates_for_core_scenarios() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let mut engine = DialogueEngine::load(&path).expect("zh_cn_hakimi.toml must load cleanly");

        let mut agg = FactAggregator::new();
        agg.lang_stack = "rust".into();
        agg.error_streak = 3;
        agg.recent_error = "cannot borrow as mutable".into();
        let bag = agg.snapshot("PostToolUse");
        let out = engine.generate(&bag, true).expect("should produce error streak roast");
        assert!(!out.text.is_empty());

        let pat_bag = agg.snapshot("UserHeadpat");
        let pat_out = engine.generate(&pat_bag, true).expect("should produce headpat line");
        assert!(!pat_out.text.is_empty());
    }

    #[test]
    fn repeated_interactions_do_not_echo_and_produce_high_variety() {
        use std::collections::HashSet;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_hakimi.toml");
        let mut engine = DialogueEngine::load(&path).expect("zh_cn_hakimi.toml must load cleanly");

        let agg = FactAggregator::new();
        let click_bag = agg.snapshot("UserClick");
        let mut click_seen = HashSet::new();
        let mut prev_click = String::new();
        for _ in 0..20 {
            let u = engine.generate(&click_bag, true).expect("UserClick must reply");
            assert_ne!(u.text, prev_click, "UserClick repeated consecutively: {}", u.text);
            prev_click = u.text.clone();
            click_seen.insert(u.text);
        }
        assert!(
            click_seen.len() >= 15,
            "Expected >=15 unique UserClick utterances in 20 rolls, got {}: {:?}",
            click_seen.len(),
            click_seen
        );

        let pat_bag = agg.snapshot("UserHeadpat");
        let mut pat_seen = HashSet::new();
        let mut prev_pat = String::new();
        for _ in 0..15 {
            let u = engine.generate(&pat_bag, true).expect("UserHeadpat must reply");
            assert_ne!(u.text, prev_pat, "UserHeadpat repeated consecutively: {}", u.text);
            prev_pat = u.text.clone();
            pat_seen.insert(u.text);
        }
        assert!(
            pat_seen.len() >= 12,
            "Expected >=12 unique UserHeadpat utterances in 15 rolls, got {}: {:?}",
            pat_seen.len(),
            pat_seen
        );

        // Fresh engine for IdleTick variety check (simulating +30s intervals past the 28s cooldown)
        let mut idle_engine = DialogueEngine::load(&path).unwrap();
        let idle_bag = agg.snapshot("IdleTick");
        let mut idle_seen = HashSet::new();
        let mut prev_idle = String::new();
        let t0 = Instant::now();
        for i in 0..20u64 {
            let t = t0 + std::time::Duration::from_secs(30 * i);
            let u = idle_engine
                .generate_at(&idle_bag, true, t)
                .expect("IdleTick must reply");
            assert_ne!(u.text, prev_idle, "IdleTick repeated consecutively: {}", u.text);
            prev_idle = u.text.clone();
            idle_seen.insert(u.text);
        }
        assert!(
            idle_seen.len() >= 15,
            "Expected >=15 unique IdleTick utterances in 20 rolls, got {}: {:?}",
            idle_seen.len(),
            idle_seen
        );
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

        // When HUD is hidden (`hud_hidden = true`), reports appear naturally mixed with ordinary lines (~50% selection share)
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
            (6..=34).contains(&report_hits),
            "Expected balanced HUD-hidden broadcast share in 40 rolls (6..=34), got {report_hits}"
        );
    }

    #[test]
    fn working_and_transcript_events_produce_high_variety_without_repetition() {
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

        let work_bag = agg.snapshot("PreToolUse");
        let mut work_seen = HashSet::new();
        let mut prev_work = String::new();
        let t0 = Instant::now();
        for i in 0..24u64 {
            let u = engine
                .generate_at(&work_bag, true, t0 + std::time::Duration::from_secs(20 * i))
                .expect("PreToolUse must reply");
            assert_ne!(u.text, prev_work, "Working line repeated consecutively: {}", u.text);
            prev_work = u.text.clone();
            work_seen.insert(u.text);
        }
        assert!(
            work_seen.len() >= 18,
            "Expected >=18 unique working lines in 24 rolls, got {}: {:?}",
            work_seen.len(),
            work_seen
        );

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
            for j in 0..8u64 {
                let t = t0 + std::time::Duration::from_secs(1000 + 60 * j);
                let u = engine
                    .generate_at(&bag, true, t)
                    .unwrap_or_else(|| panic!("{ev} must generate reply"));
                assert_ne!(u.text, prev, "{ev} repeated consecutively: {}", u.text);
                prev = u.text.clone();
                seen.insert(u.text);
            }
            assert!(
                seen.len() >= 5,
                "Expected >=5 distinct lines for {ev}, got {}",
                seen.len()
            );
        }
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
    fn loads_zh_cn_wuning_corpus_with_detective_voice_and_high_variety() {
        use std::collections::HashSet;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_wuning.toml");
        let raw = fs::read_to_string(&path).expect("zh_cn_wuning.toml must exist");
        for forbidden in ["喵", "哈基米", "杰米奈", "大豆包"] {
            assert!(
                !raw.contains(forbidden),
                "zh_cn_wuning.toml must not contain '{forbidden}'"
            );
        }

        let mut engine =
            DialogueEngine::load(&path).expect("zh_cn_wuning.toml must load cleanly");

        let mut agg = FactAggregator::new();
        agg.lang_stack = "rust".into();
        agg.project_name = "SilverCase".into();
        agg.model_short = "Hydrogen".into();
        agg.active_step = "核查不在场证明".into();
        agg.step_done = 2;
        agg.step_total = 5;

        let start_u = engine
            .generate(&agg.snapshot("SessionStart"), true)
            .expect("SessionStart must reply");
        assert!(!start_u.text.is_empty());

        let click_bag = agg.snapshot("UserClick");
        let mut click_seen = HashSet::new();
        let t0 = Instant::now();
        for i in 0..12u64 {
            let u = engine
                .generate_at(&click_bag, true, t0 + std::time::Duration::from_secs(10 * i))
                .expect("UserClick must reply");
            assert!(!u.text.contains("喵"));
            click_seen.insert(u.text);
        }
        assert!(
            click_seen.len() >= 8,
            "Expected >=8 unique click lines, got {}",
            click_seen.len()
        );

        let pat_u = engine
            .generate(&agg.snapshot("UserHeadpat"), true)
            .expect("UserHeadpat must reply");
        assert!(!pat_u.text.is_empty());

        let drag_u = engine
            .generate(&agg.snapshot("UserDrag"), true)
            .expect("UserDrag must reply");
        assert!(!drag_u.text.is_empty());

        let work_bag = agg.snapshot("PreToolUse");
        let mut work_seen = HashSet::new();
        let mut prev_work = String::new();
        for i in 0..20u64 {
            let u = engine
                .generate_at(
                    &work_bag,
                    true,
                    t0 + std::time::Duration::from_secs(200 + 20 * i),
                )
                .expect("PreToolUse must reply");
            assert_ne!(u.text, prev_work, "Working line repeated consecutively");
            prev_work = u.text.clone();
            work_seen.insert(u.text);
        }
        assert!(
            work_seen.len() >= 14,
            "Expected >=14 unique working lines in 20 rolls, got {}",
            work_seen.len()
        );

        agg.error_streak = 3;
        agg.recent_error = "cannot borrow as mutable".into();
        let err_u = engine
            .generate(&agg.snapshot("PostToolUse"), true)
            .expect("ErrorStreak must reply");
        assert!(!err_u.text.is_empty());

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
            for j in 0..8u64 {
                let t = t0 + std::time::Duration::from_secs(2000 + 60 * j);
                let u = engine
                    .generate_at(&bag, true, t)
                    .unwrap_or_else(|| panic!("{ev} must reply"));
                assert_ne!(u.text, prev, "{ev} repeated consecutively: {}", u.text);
                prev = u.text.clone();
                seen.insert(u.text);
            }
            assert!(
                seen.len() >= 4,
                "Expected >=4 distinct lines for {ev}, got {}",
                seen.len()
            );
        }
    }

    #[test]
    fn settings_cfg_events_generate_across_both_character_packs() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue");
        let hakimi_path = root.join("zh_cn_hakimi.toml");
        let wuning_path = root.join("zh_cn_wuning.toml");

        let mut hakimi = DialogueEngine::load(&hakimi_path).expect("hakimi must load");
        let mut wuning = DialogueEngine::load(&wuning_path).expect("wuning must load");

        let agg = FactAggregator::new();
        let settings_events = [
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

        for ev in settings_events {
            let bag = agg.snapshot(ev);
            let hu = hakimi
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("hakimi missing settings event {ev}"));
            let wu = wuning
                .generate(&bag, true)
                .unwrap_or_else(|| panic!("wuning missing settings event {ev}"));
            assert!(!hu.text.is_empty(), "hakimi empty text for {ev}");
            assert!(!wu.text.is_empty(), "wuning empty text for {ev}");
            assert_ne!(hu.text, wu.text, "both packs should sound distinct for {ev}");
            for forbidden in ["喵", "哈基米", "杰米奈", "大豆包"] {
                assert!(
                    !wu.text.contains(forbidden),
                    "wuning {ev} leaked forbidden word '{forbidden}': {}",
                    wu.text
                );
            }
        }
    }

    #[test]
    fn english_corpora_generate_clean_distinct_voice_and_settings_events() {
        use std::collections::HashSet;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue");
        let mut hakimi = DialogueEngine::load(&root.join("en_hakimi.toml")).expect("en_hakimi load");
        let mut wuning = DialogueEngine::load(&root.join("en_wuning.toml")).expect("en_wuning load");

        let mut agg = FactAggregator::new();
        agg.lang_stack = "rust".into();
        agg.project_name = "SilverCase".into();
        agg.model_short = "Hydrogen".into();
        agg.active_step = "Inspect alibi".into();
        agg.step_done = 2;
        agg.step_total = 5;

        let click_bag = agg.snapshot("UserClick");
        let mut h_seen = HashSet::new();
        let mut w_seen = HashSet::new();
        let t0 = Instant::now();
        for i in 0..12u64 {
            let t = t0 + std::time::Duration::from_secs(10 * i);
            let hu = hakimi.generate_at(&click_bag, true, t).expect("en hakimi UserClick");
            let wu = wuning.generate_at(&click_bag, true, t).expect("en wuning UserClick");
            assert!(!hu.text.contains('`'), "raw backtick in hakimi en: {}", hu.text);
            assert!(!wu.text.contains('`'), "raw backtick in wuning en: {}", wu.text);
            assert!(!wu.text.to_ascii_lowercase().contains("nya"));
            assert!(!wu.text.to_ascii_lowercase().contains("hakimi"));
            h_seen.insert(hu.text);
            w_seen.insert(wu.text);
        }
        assert!(h_seen.len() >= 8, "expected >=8 distinct en hakimi click lines, got {}", h_seen.len());
        assert!(w_seen.len() >= 7, "expected >=7 distinct en wuning click lines, got {}", w_seen.len());

        for ev in [
            "SessionStart",
            "PreToolUse",
            "Stop",
            "UserHeadpat",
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
        ] {
            let bag = agg.snapshot(ev);
            let hu = hakimi.generate(&bag, true).unwrap_or_else(|| panic!("en hakimi missing {ev}"));
            let wu = wuning.generate(&bag, true).unwrap_or_else(|| panic!("en wuning missing {ev}"));
            assert!(!hu.text.is_empty());
            assert!(!wu.text.is_empty());
            assert_ne!(hu.text, wu.text);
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
}
