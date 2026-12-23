use crate::state::FactBag;
use rand::Rng;
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateOp {
    Eq,
    Neq,
    Gte,
    Lte,
    Contains,
    Exists,
    In,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum PredicateValue {
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<String>),
}

impl PredicateValue {
    fn as_str_val(&self) -> Option<String> {
        match self {
            Self::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
            Self::Num(n) => Some(n.to_string()),
            Self::Str(s) => Some(s.clone()),
            Self::List(_) => None,
        }
    }

    fn as_num(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Str(s) => s.parse::<f64>().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Predicate {
    pub key: String,
    pub op: PredicateOp,
    #[serde(default = "default_true_val")]
    pub value: PredicateValue,
}

fn default_true_val() -> PredicateValue {
    PredicateValue::Bool(true)
}

impl Predicate {
    pub fn matches(&self, bag: &FactBag) -> bool {
        match self.op {
            PredicateOp::Exists => {
                let want = match self.value {
                    PredicateValue::Bool(b) => b,
                    _ => true,
                };
                let exists = bag
                    .get_str(&self.key)
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
                    || bag.get_num(&self.key).is_some();
                exists == want
            }
            PredicateOp::Eq => {
                if let (Some(actual), Some(target)) = (bag.get_num(&self.key), self.value.as_num())
                {
                    return (actual - target).abs() < 1e-6;
                }
                if let (Some(actual), Some(target)) = (bag.get_str(&self.key), self.value.as_str_val())
                {
                    return actual == target;
                }
                false
            }
            PredicateOp::Neq => {
                if let (Some(actual), Some(target)) = (bag.get_num(&self.key), self.value.as_num())
                {
                    return (actual - target).abs() >= 1e-6;
                }
                if let (Some(actual), Some(target)) = (bag.get_str(&self.key), self.value.as_str_val())
                {
                    return actual != target;
                }
                true
            }
            PredicateOp::Gte => {
                let Some(actual) = bag
                    .get_num(&self.key)
                    .or_else(|| bag.get_str(&self.key).and_then(|s| s.parse::<f64>().ok()))
                else {
                    return false;
                };
                self.value.as_num().map(|t| actual >= t).unwrap_or(false)
            }
            PredicateOp::Lte => {
                let Some(actual) = bag
                    .get_num(&self.key)
                    .or_else(|| bag.get_str(&self.key).and_then(|s| s.parse::<f64>().ok()))
                else {
                    return false;
                };
                self.value.as_num().map(|t| actual <= t).unwrap_or(false)
            }
            PredicateOp::Contains => {
                let Some(actual) = bag.get_str(&self.key) else {
                    return false;
                };
                let Some(needle) = self.value.as_str_val() else {
                    return false;
                };
                actual.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
            }
            PredicateOp::In => {
                let Some(actual) = bag.get_str(&self.key) else {
                    return false;
                };
                match &self.value {
                    PredicateValue::List(list) => list.iter().any(|x| x == actual),
                    PredicateValue::Str(s) => s.split(',').any(|x| x.trim() == actual),
                    _ => false,
                }
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub id: String,
    #[serde(default = "default_topic")]
    pub topic: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub urgency: i32,
    #[serde(default = "default_cooldown")]
    pub cooldown_secs: f32,
    #[serde(default = "default_weight")]
    pub weight: f32,
    pub entry: String,
    #[serde(default)]
    pub expression: Option<String>,
    #[serde(default)]
    pub bypass_budget: bool,
    #[serde(default)]
    pub predicates: Vec<Predicate>,
}

fn default_topic() -> String {
    "general".into()
}
fn default_cooldown() -> f32 {
    15.0
}
fn default_weight() -> f32 {
    1.0
}

pub fn has_matching_rule(rules: &[Rule], bag: &FactBag) -> bool {
    rules
        .iter()
        .any(|r| r.predicates.iter().all(|p| p.matches(bag)))
}

#[derive(Debug, Default)]
pub struct RuleMatcherState {
    pub rule_last_fired: HashMap<String, Instant>,
    pub topic_last_fired: HashMap<String, Instant>,
}

impl RuleMatcherState {
    pub fn record_fired(&mut self, rule: &Rule, now: Instant) {
        self.rule_last_fired.insert(rule.id.clone(), now);
        self.topic_last_fired.insert(rule.topic.clone(), now);
    }

    pub fn select_rule<'a, R: Rng>(
        &self,
        rules: &'a [Rule],
        bag: &FactBag,
        now: Instant,
        rng: &mut R,
    ) -> Option<&'a Rule> {
        let mut candidates: Vec<(&'a Rule, f32)> = Vec::new();
        let mut max_score = f32::NEG_INFINITY;

        for rule in rules {
            if let Some(last) = self.rule_last_fired.get(&rule.id) {
                if now.duration_since(*last).as_secs_f32() < rule.cooldown_secs {
                    continue;
                }
            }
            if !rule.predicates.iter().all(|p| p.matches(bag)) {
                continue;
            }

            let topic_decay = self
                .topic_last_fired
                .get(&rule.topic)
                .map(|t| {
                    let secs = now.duration_since(*t).as_secs_f32();
                    16.0 * (-secs / 45.0).exp()
                })
                .unwrap_or(0.0);

            let score = (rule.predicates.len() as f32) * 10.0
                + (rule.priority as f32)
                + (rule.urgency as f32)
                - topic_decay;

            if score > max_score {
                max_score = score;
            }
            candidates.push((rule, score));
        }

        if candidates.is_empty() {
            return None;
        }

        let top_band: Vec<&'a Rule> = candidates
            .into_iter()
            .filter(|(_, s)| *s >= max_score - 5.0)
            .map(|(r, _)| r)
            .collect();

        let total_w: f32 = top_band.iter().map(|r| r.weight.max(0.01)).sum();
        if total_w <= 0.0 {
            return top_band.first().copied();
        }
        let mut pick = rng.gen_range(0.0..total_w);
        for r in &top_band {
            let w = r.weight.max(0.01);
            if pick <= w {
                return Some(r);
            }
            pick -= w;
        }
        top_band.last().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use std::time::Duration;

    #[test]
    fn specificity_scoring_prefers_more_matched_predicates_and_respects_cooldown() {
        let mut scalars = HashMap::new();
        scalars.insert("event_kind".into(), "PostToolUse".into());
        scalars.insert("lang_stack".into(), "rust".into());
        let mut numbers = HashMap::new();
        numbers.insert("error_streak".into(), 3.0);
        let bag = FactBag { scalars, numbers };

        let generic = Rule {
            id: "generic_err".into(),
            topic: "err".into(),
            priority: 0,
            urgency: 0,
            cooldown_secs: 10.0,
            weight: 1.0,
            entry: "generic".into(),
            expression: None,
            bypass_budget: false,
            predicates: vec![Predicate {
                key: "event_kind".into(),
                op: PredicateOp::Eq,
                value: PredicateValue::Str("PostToolUse".into()),
            }],
        };

        let specific = Rule {
            id: "rust_streak".into(),
            topic: "err_rust".into(),
            priority: 2,
            urgency: 3,
            cooldown_secs: 30.0,
            weight: 1.0,
            entry: "rust_streak".into(),
            expression: Some("aggrieved".into()),
            bypass_budget: false,
            predicates: vec![
                Predicate {
                    key: "event_kind".into(),
                    op: PredicateOp::Eq,
                    value: PredicateValue::Str("PostToolUse".into()),
                },
                Predicate {
                    key: "lang_stack".into(),
                    op: PredicateOp::Eq,
                    value: PredicateValue::Str("rust".into()),
                },
                Predicate {
                    key: "error_streak".into(),
                    op: PredicateOp::Gte,
                    value: PredicateValue::Num(3.0),
                },
            ],
        };

        let rules = vec![generic, specific];
        let mut state = RuleMatcherState::default();
        let mut rng = StdRng::seed_from_u64(42);
        let t0 = Instant::now();

        let first = state.select_rule(&rules, &bag, t0, &mut rng).unwrap();
        assert_eq!(first.id, "rust_streak");
        state.record_fired(first, t0);

        // Within cooldown, falls back to generic rule
        let second = state
            .select_rule(&rules, &bag, t0 + Duration::from_secs(5), &mut rng)
            .unwrap();
        assert_eq!(second.id, "generic_err");
    }
}
