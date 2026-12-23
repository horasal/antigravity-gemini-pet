use crate::i18n::{Lang, localize_live_status, localize_reset_label};
use crate::state::FactBag;
use rand::Rng;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fmt;

const MAX_DEPTH: usize = 24;

/// Dynamic symbols populated per utterance by [`GrammarRequest::from_fact_bag`].
pub const KNOWN_TRANSIENT_SYMBOLS: &[&str] = &[
    "file_name",
    "file_mention",
    "cmd_short",
    "err_count",
    "lang_label",
    "time_adverb",
    "ctx_num",
    "cache_num",
    "quota_num",
    "pat_combo",
    "model_label",
    "project_name",
    "project_clause",
    "ctx_k",
    "quota_reset_str",
    "reset_clause",
    "weekly_clause",
    "quota_clause",
    "session_title",
    "active_step",
    "step_progress",
    "focus_text",
    "tool_summary",
    "turn_tools",
    "active_sess_num",
    "subagent_num",
    "session_mins",
    "tool_cat_label",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ChoiceDef {
    Plain(String),
    Rich {
        text: String,
        #[serde(default = "default_one")]
        weight: f32,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        requires_tags: Vec<String>,
        #[serde(default)]
        forbids_tags: Vec<String>,
    },
}

fn default_one() -> f32 {
    1.0
}

impl ChoiceDef {
    #[cfg(test)]
    pub fn plain(s: impl Into<String>) -> Self {
        Self::Plain(s.into())
    }

    #[cfg(test)]
    pub fn rich(s: impl Into<String>, weight: f32, tags: Vec<String>) -> Self {
        Self::Rich {
            text: s.into(),
            weight,
            tags,
            requires_tags: Vec::new(),
            forbids_tags: Vec::new(),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Plain(s) => s,
            Self::Rich { text, .. } => text,
        }
    }

    pub fn weight(&self) -> f32 {
        match self {
            Self::Plain(_) => 1.0,
            Self::Rich { weight, .. } => *weight,
        }
    }

    pub fn tags(&self) -> &[String] {
        match self {
            Self::Plain(_) => &[],
            Self::Rich { tags, .. } => tags,
        }
    }

    pub fn requires_tags(&self) -> &[String] {
        match self {
            Self::Plain(_) => &[],
            Self::Rich { requires_tags, .. } => requires_tags,
        }
    }

    pub fn forbids_tags(&self) -> &[String] {
        match self {
            Self::Plain(_) => &[],
            Self::Rich { forbids_tags, .. } => forbids_tags,
        }
    }
}

/// Segment inside a symbol reference `#segment...#`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymSegment {
    Literal(String),
    Var(String),
}

/// Typed AST node produced by [`parse_template`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Var(String),
    Symbol(Vec<SymSegment>),
    Assign {
        var: String,
        value: Vec<TemplateNode>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledTemplate {
    pub nodes: Vec<TemplateNode>,
}

impl CompiledTemplate {
    /// Creates an AST containing pure literal text that will never be re-parsed.
    pub fn literal(text: impl Into<String>) -> Self {
        let s = text.into();
        if s.is_empty() {
            Self { nodes: Vec::new() }
        } else {
            Self {
                nodes: vec![TemplateNode::Text(s)],
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateParseError {
    pub byte_offset: usize,
    pub message: String,
}

impl fmt::Display for TemplateParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}: {}", self.byte_offset, self.message)
    }
}

impl std::error::Error for TemplateParseError {}

/// Pre-compiled choice used at runtime.
/// Static corpus choices are compiled once at load time via [`CompiledChoice::compile`];
/// dynamic runtime facts use [`CompiledChoice::literal`] / [`CompiledChoice::literal_rich`]
/// so untrusted data (commands, file names, titles) is strictly separated from template code.
#[derive(Debug, Clone)]
pub struct CompiledChoice {
    pub template: CompiledTemplate,
    pub weight: f32,
    pub tags: Vec<String>,
    pub requires_tags: Vec<String>,
    pub forbids_tags: Vec<String>,
}

impl CompiledChoice {
    pub fn compile(def: &ChoiceDef) -> Result<Self, TemplateParseError> {
        let template = parse_template(def.text())?;
        Ok(Self {
            template,
            weight: def.weight(),
            tags: def.tags().to_vec(),
            requires_tags: def.requires_tags().to_vec(),
            forbids_tags: def.forbids_tags().to_vec(),
        })
    }

    pub fn literal(text: impl Into<String>) -> Self {
        Self {
            template: CompiledTemplate::literal(text),
            weight: 1.0,
            tags: Vec::new(),
            requires_tags: Vec::new(),
            forbids_tags: Vec::new(),
        }
    }

    pub fn literal_rich(text: impl Into<String>, weight: f32, tags: Vec<String>) -> Self {
        Self {
            template: CompiledTemplate::literal(text),
            weight,
            tags,
            requires_tags: Vec::new(),
            forbids_tags: Vec::new(),
        }
    }
}

/// Compiles a dialogue template string into a typed AST using a recursive-descent parser.
///
/// Supported syntax:
/// - Scoped assignment: `[var = expr]` (optional whitespace around `=`, arbitrary nested nodes in `expr`)
/// - Symbol reference: `#symbol#` or `#prefix_${var}_suffix#`
/// - Variable interpolation: `${var}` (works both in plain text and inside `#...#`)
/// - Escapes: `\#`, `\[`, `\]`, `\$`, `\\`
/// - Non-assignment brackets (e.g. `[ui.theme]`) and standalone `#` (e.g. `C#`, `#1`) are preserved as literal text.
pub fn parse_template(input: &str) -> Result<CompiledTemplate, TemplateParseError> {
    let mut parser = TemplateParser { src: input, pos: 0 };
    let nodes = parser.parse_nodes(false)?;
    Ok(CompiledTemplate { nodes })
}

struct TemplateParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> TemplateParser<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.src.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes().get(self.pos + offset).copied()
    }

    fn push_char(nodes: &mut Vec<TemplateNode>, c: char) {
        if let Some(TemplateNode::Text(existing)) = nodes.last_mut() {
            existing.push(c);
        } else {
            let mut s = String::new();
            s.push(c);
            nodes.push(TemplateNode::Text(s));
        }
    }

    fn parse_nodes(&mut self, stop_at_rbracket: bool) -> Result<Vec<TemplateNode>, TemplateParseError> {
        let mut nodes = Vec::new();
        while let Some(b) = self.peek() {
            if stop_at_rbracket && b == b']' {
                break;
            }
            match b {
                b'\\' => {
                    if let Some(next) = self.peek_at(1) {
                        if matches!(next, b'#' | b'[' | b']' | b'$' | b'\\') {
                            Self::push_char(&mut nodes, next as char);
                            self.pos += 2;
                            continue;
                        }
                    }
                    Self::push_char(&mut nodes, '\\');
                    self.pos += 1;
                }
                b'[' if !stop_at_rbracket => {
                    if let Some(assign) = self.try_parse_assign()? {
                        nodes.push(assign);
                    } else {
                        Self::push_char(&mut nodes, '[');
                        self.pos += 1;
                    }
                }
                b'$' if self.peek_at(1) == Some(b'{') => {
                    let var = self.parse_var_interpolation()?;
                    nodes.push(TemplateNode::Var(var));
                }
                b'#' => {
                    if self.looks_like_symbol_start() {
                        let segments = self.parse_symbol_ref()?;
                        nodes.push(TemplateNode::Symbol(segments));
                    } else {
                        Self::push_char(&mut nodes, '#');
                        self.pos += 1;
                    }
                }
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    Self::push_char(&mut nodes, ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Ok(nodes)
    }

    fn try_parse_assign(&mut self) -> Result<Option<TemplateNode>, TemplateParseError> {
        let start = self.pos;
        debug_assert_eq!(self.peek(), Some(b'['));
        let bytes = self.bytes();
        let mut cursor = start + 1;

        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
            cursor += 1;
        }
        let ident_start = cursor;
        if cursor >= bytes.len() || !is_ident_start(bytes[cursor]) {
            return Ok(None);
        }
        cursor += 1;
        while cursor < bytes.len() && is_ident_char(bytes[cursor]) {
            cursor += 1;
        }
        let ident_end = cursor;
        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            return Ok(None);
        }

        // Committed to assignment `[var = expr]`.
        let var = self.src[ident_start..ident_end].to_string();
        self.pos = cursor + 1;
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }

        let mut value = self.parse_nodes(true)?;
        if self.peek() != Some(b']') {
            return Err(TemplateParseError {
                byte_offset: start,
                message: format!("unclosed assignment directive `[{var}=...`"),
            });
        }
        self.pos += 1; // consume ']'

        // Trim trailing horizontal whitespace inside `[var = val ]`.
        if let Some(TemplateNode::Text(last)) = value.last_mut() {
            let trimmed_len = last.trim_end_matches([' ', '\t']).len();
            last.truncate(trimmed_len);
            if last.is_empty() {
                value.pop();
            }
        }

        Ok(Some(TemplateNode::Assign { var, value }))
    }

    fn parse_var_interpolation(&mut self) -> Result<String, TemplateParseError> {
        let start = self.pos;
        debug_assert_eq!(self.peek(), Some(b'$'));
        debug_assert_eq!(self.peek_at(1), Some(b'{'));
        self.pos += 2;
        let ident_start = self.pos;
        if let Some(b) = self.peek() {
            if is_ident_start(b) {
                self.pos += 1;
                while let Some(c) = self.peek() {
                    if is_ident_char(c) {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        let ident_end = self.pos;
        if ident_end == ident_start {
            return Err(TemplateParseError {
                byte_offset: start,
                message: "empty or invalid variable name inside `${...}`".into(),
            });
        }
        if self.peek() != Some(b'}') {
            return Err(TemplateParseError {
                byte_offset: start,
                message: "unclosed variable interpolation `${...}`".into(),
            });
        }
        self.pos += 1; // consume '}'
        Ok(self.src[ident_start..ident_end].to_string())
    }

    fn looks_like_symbol_start(&self) -> bool {
        match self.peek_at(1) {
            Some(b) if is_ident_start(b) => true,
            Some(b'$') if self.peek_at(2) == Some(b'{') => true,
            _ => false,
        }
    }

    fn parse_symbol_ref(&mut self) -> Result<Vec<SymSegment>, TemplateParseError> {
        let start = self.pos;
        debug_assert_eq!(self.peek(), Some(b'#'));
        self.pos += 1;

        let mut segments: Vec<SymSegment> = Vec::new();
        let mut lit_buf = String::new();

        while let Some(b) = self.peek() {
            match b {
                b'#' => {
                    if !lit_buf.is_empty() {
                        segments.push(SymSegment::Literal(lit_buf));
                    }
                    self.pos += 1;
                    if segments.is_empty() {
                        return Err(TemplateParseError {
                            byte_offset: start,
                            message: "empty symbol reference `##`".into(),
                        });
                    }
                    return Ok(segments);
                }
                b'$' if self.peek_at(1) == Some(b'{') => {
                    if !lit_buf.is_empty() {
                        segments.push(SymSegment::Literal(std::mem::take(&mut lit_buf)));
                    }
                    let var = self.parse_var_interpolation()?;
                    segments.push(SymSegment::Var(var));
                }
                c if is_ident_char(c) => {
                    lit_buf.push(c as char);
                    self.pos += 1;
                }
                _ => {
                    return Err(TemplateParseError {
                        byte_offset: start,
                        message: format!(
                            "unclosed or invalid symbol reference starting at `{}`",
                            &self.src[start..self.pos.min(self.src.len())]
                        ),
                    });
                }
            }
        }

        Err(TemplateParseError {
            byte_offset: start,
            message: "unclosed symbol reference `#...` at end of template".into(),
        })
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Compiles a raw TOML grammar table into pre-parsed ASTs and validates all symbol references.
pub fn compile_and_validate_grammar(
    rule_entries: &[&str],
    raw: &HashMap<String, Vec<ChoiceDef>>,
) -> Result<HashMap<String, Vec<CompiledChoice>>, String> {
    let mut compiled: HashMap<String, Vec<CompiledChoice>> = HashMap::with_capacity(raw.len());
    for (sym, choices) in raw {
        let mut out = Vec::with_capacity(choices.len());
        for (idx, def) in choices.iter().enumerate() {
            let c = CompiledChoice::compile(def).map_err(|e| {
                format!("grammar syntax error in `{sym}` choice #{idx}: {e}")
            })?;
            out.push(c);
        }
        compiled.insert(sym.clone(), out);
    }

    let transient_set: HashSet<&str> = KNOWN_TRANSIENT_SYMBOLS.iter().copied().collect();

    for entry in rule_entries {
        if !compiled.contains_key(*entry) && !transient_set.contains(*entry) {
            return Err(format!("rule references undefined entry symbol `{entry}`"));
        }
    }

    for (sym, choices) in &compiled {
        for (idx, choice) in choices.iter().enumerate() {
            validate_nodes(sym, idx, &choice.template.nodes, &compiled, &transient_set)?;
        }
    }

    Ok(compiled)
}

fn validate_nodes(
    owner: &str,
    choice_idx: usize,
    nodes: &[TemplateNode],
    grammar: &HashMap<String, Vec<CompiledChoice>>,
    transient_set: &HashSet<&str>,
) -> Result<(), String> {
    for node in nodes {
        match node {
            TemplateNode::Text(_) | TemplateNode::Var(_) => {}
            TemplateNode::Assign { value, .. } => {
                validate_nodes(owner, choice_idx, value, grammar, transient_set)?;
            }
            TemplateNode::Symbol(segments) => {
                if segments.len() == 1 {
                    if let SymSegment::Literal(name) = &segments[0] {
                        if !grammar.contains_key(name) && !transient_set.contains(name.as_str()) {
                            return Err(format!(
                                "undefined symbol `#{name}#` referenced in `{owner}` choice #{choice_idx}"
                            ));
                        }
                        continue;
                    }
                }
                // Parameterized symbol like `opener_${mood}`: verify at least one matching key exists.
                let matched = grammar.keys().any(|k| segments_could_match(segments, k))
                    || transient_set.iter().any(|k| segments_could_match(segments, k));
                if !matched {
                    let pattern = format_segments(segments);
                    return Err(format!(
                        "parameterized symbol `#{pattern}#` in `{owner}` choice #{choice_idx} matches no defined symbol"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn segments_could_match(segments: &[SymSegment], candidate: &str) -> bool {
    let mut rest = candidate;
    for (idx, seg) in segments.iter().enumerate() {
        match seg {
            SymSegment::Literal(lit) => {
                if idx == 0 {
                    let Some(after) = rest.strip_prefix(lit.as_str()) else {
                        return false;
                    };
                    rest = after;
                } else if idx + 1 == segments.len() {
                    return rest.ends_with(lit.as_str());
                } else {
                    let Some(pos) = rest.find(lit.as_str()) else {
                        return false;
                    };
                    rest = &rest[pos + lit.len()..];
                }
            }
            SymSegment::Var(_) => {
                // Var matches 0+ chars bounded by subsequent literal segments.
            }
        }
    }
    true
}

fn format_segments(segments: &[SymSegment]) -> String {
    let mut out = String::new();
    for seg in segments {
        match seg {
            SymSegment::Literal(s) => out.push_str(s),
            SymSegment::Var(v) => {
                out.push_str("${");
                out.push_str(v);
                out.push('}');
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct GrammarRequest {
    pub transient_rules: HashMap<String, Vec<CompiledChoice>>,
    pub initial_vars: HashMap<String, String>,
}

impl GrammarRequest {
    #[allow(dead_code)]
    pub fn from_fact_bag(bag: &FactBag) -> Self {
        Self::from_fact_bag_for_lang(bag, Lang::Zh)
    }

    pub fn from_fact_bag_for_lang(bag: &FactBag, lang_ui: Lang) -> Self {
        if lang_ui == Lang::En {
            return Self::from_fact_bag_en(bag);
        }
        let mut transient_rules = HashMap::new();
        let mut initial_vars = HashMap::new();

        let file = bag.get_str("last_file").unwrap_or("");
        if !file.is_empty() {
            transient_rules.insert(
                "file_name".into(),
                vec![CompiledChoice::literal_rich(
                    format!(" {file} "),
                    1.0,
                    vec!["has:file".into()],
                )],
            );
            transient_rules.insert(
                "file_mention".into(),
                vec![
                    CompiledChoice::literal_rich(format!("{file}"), 2.0, vec!["has:file".into()]),
                    CompiledChoice::literal_rich(
                        format!("{file} 这边"),
                        1.5,
                        vec!["has:file".into()],
                    ),
                    CompiledChoice::literal_rich(
                        format!("{file} 那一处"),
                        1.1,
                        vec!["has:file".into()],
                    ),
                    CompiledChoice::literal_rich(
                        format!("一份叫 {file} 的改动"),
                        0.9,
                        vec!["has:file".into()],
                    ),
                    CompiledChoice::literal(""),
                ],
            );
        } else {
            transient_rules.insert("file_name".into(), vec![CompiledChoice::literal("")]);
            transient_rules.insert("file_mention".into(), vec![CompiledChoice::literal("")]);
        }

        let cmd = bag.get_str("last_command").unwrap_or("");
        if !cmd.is_empty() {
            transient_rules.insert(
                "cmd_short".into(),
                vec![CompiledChoice::literal_rich(
                    format!("「{cmd}」"),
                    1.0,
                    vec!["has:cmd".into()],
                )],
            );
        } else {
            transient_rules.insert(
                "cmd_short".into(),
                vec![
                    CompiledChoice::literal("这轮步骤"),
                    CompiledChoice::literal("当前这波操作"),
                    CompiledChoice::literal("手头这串命令"),
                ],
            );
        }

        let streak = bag.get_num("error_streak").unwrap_or(0.0) as u32;
        transient_rules.insert(
            "err_count".into(),
            vec![CompiledChoice::literal(streak.max(1).to_string())],
        );

        let lang = bag.get_str("lang_stack").unwrap_or("unknown");
        let lang_label = match lang {
            "rust" => "Rust",
            "typescript" => "TS",
            "python" => "Python",
            "go" => "Go",
            _ => "代码",
        };
        transient_rules.insert("lang_label".into(), vec![CompiledChoice::literal(lang_label)]);
        initial_vars.insert("lang".into(), lang.to_string());

        let hour = bag.get_num("hour").unwrap_or(12.0) as u32;
        let time_choices = match hour {
            0..=4 => vec!["大半夜的", "凌晨时分", "深夜档"],
            5..=8 => vec!["大清早的", "早起档", "晨光微亮"],
            9..=11 => vec!["上午好", "这会儿", "一上午"],
            12..=13 => vec!["大中午的", "午间时刻", "刚过正午"],
            14..=17 => vec!["下午茶时间", "午后这段", "这会儿"],
            18..=21 => vec!["傍晚时分", "晚间开工", "夜色刚起"],
            _ => vec!["这么晚了", "深夜时段", "深夜加班中"],
        };
        let mut time_vec: Vec<CompiledChoice> = time_choices
            .into_iter()
            .map(|t| CompiledChoice::literal_rich(t, 1.0, vec!["t:time".into()]))
            .collect();
        time_vec.push(CompiledChoice::literal(""));
        transient_rules.insert("time_adverb".into(), time_vec);

        let ctx_str = match bag.get_num("ctx_pct") {
            Some(c) => format!("{}%", c.round() as i32),
            None => "—".to_string(),
        };
        transient_rules.insert("ctx_num".into(), vec![CompiledChoice::literal(ctx_str)]);
        let cache_pct = bag.get_num("cache_hit_pct").unwrap_or(0.0).round() as i32;
        transient_rules.insert(
            "cache_num".into(),
            vec![CompiledChoice::literal(format!("{cache_pct}%"))],
        );
        let quota_str = match bag.get_num("quota_pct") {
            Some(q) => format!("{}%", q.round() as i32),
            None => "—".to_string(),
        };
        transient_rules.insert(
            "quota_num".into(),
            vec![CompiledChoice::literal(quota_str)],
        );

        let combo = bag.get_num("headpat_combo").unwrap_or(1.0) as u32;
        transient_rules.insert(
            "pat_combo".into(),
            vec![CompiledChoice::literal(combo.to_string())],
        );

        let model_short = bag.get_str("model_short").unwrap_or("");
        let model_label = if model_short.is_empty() {
            "当前模型".to_string()
        } else {
            model_short.to_string()
        };
        transient_rules.insert(
            "model_label".into(),
            vec![CompiledChoice::literal(model_label)],
        );

        let proj = bag.get_str("project_name").unwrap_or("");
        transient_rules.insert(
            "project_name".into(),
            vec![CompiledChoice::literal(if proj.is_empty() {
                "当前委托".to_string()
            } else {
                format!("「{proj}」")
            })],
        );
        let project_choices = if proj.is_empty() {
            vec![CompiledChoice::literal("")]
        } else {
            vec![
                CompiledChoice::literal_rich(
                    format!("正在看管项目「{proj}」，"),
                    1.2,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("把视角切到「{proj}」这边，"),
                    1.0,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("锁定「{proj}」工作区，"),
                    1.0,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("正在关注项目「{proj}」，"),
                    0.8,
                    vec!["has:proj".into()],
                ),
            ]
        };
        transient_rules.insert("project_clause".into(), project_choices);

        let total_k = bag.get_num("total_k").unwrap_or(0.0).round() as u64;
        transient_rules.insert(
            "ctx_k".into(),
            vec![CompiledChoice::literal(format!("{total_k}K"))],
        );

        let reset = bag.get_str("quota_reset").unwrap_or("");
        transient_rules.insert(
            "quota_reset_str".into(),
            vec![CompiledChoice::literal(reset)],
        );
        let reset_clause = if reset.is_empty() {
            String::new()
        } else if reset == "即将刷新" {
            "（即将刷新）".to_string()
        } else {
            format!("（{reset} 后重置）")
        };
        transient_rules.insert(
            "reset_clause".into(),
            vec![CompiledChoice::literal(reset_clause)],
        );

        let weekly_clause = bag
            .get_num("quota_weekly_pct")
            .map(|v| format!("，周限还剩 {}%", v.round() as i32))
            .unwrap_or_default();
        transient_rules.insert(
            "weekly_clause".into(),
            vec![CompiledChoice::literal(weekly_clause)],
        );

        let win_label = bag.get_str("quota_window").unwrap_or("5h");
        let is_weekly = win_label.eq_ignore_ascii_case("Wk");
        let quota_choices = match bag.get_num("quota_pct") {
            Some(v) => {
                let pct = v.round() as i32;
                if is_weekly {
                    vec![
                        CompiledChoice::literal(format!("本周配额剩 {pct}%")),
                        CompiledChoice::literal(format!("周限余量 {pct}%")),
                        CompiledChoice::literal(format!("手头还握着 {pct}% 的本周配额")),
                    ]
                } else {
                    vec![
                        CompiledChoice::literal(format!("5h 配额剩 {pct}%")),
                        CompiledChoice::literal(format!("5h 电量还有 {pct}%")),
                        CompiledChoice::literal(format!("五小时窗口余量 {pct}%")),
                        CompiledChoice::literal(format!("手头还握着 {pct}% 的 5h 配额")),
                    ]
                }
            }
            None => {
                if is_weekly {
                    vec![CompiledChoice::literal("本周配额待刷新")]
                } else {
                    vec![CompiledChoice::literal("5h 配额待刷新")]
                }
            }
        };
        transient_rules.insert("quota_clause".into(), quota_choices);

        let sess = bag.get_str("session_title").unwrap_or("");
        let sess_val = if sess.is_empty() { "新会话" } else { sess };
        transient_rules.insert(
            "session_title".into(),
            vec![CompiledChoice::literal(format!("「{sess_val}」"))],
        );

        let step = bag.get_str("active_step").unwrap_or("");
        let step_choices = if step.is_empty() {
            vec![
                CompiledChoice::literal("手头这一步"),
                CompiledChoice::literal("当前小目标"),
            ]
        } else {
            vec![CompiledChoice::literal(format!("「{step}」"))]
        };
        transient_rules.insert("active_step".into(), step_choices);

        let progress = bag.get_str("step_progress").unwrap_or("");
        transient_rules.insert(
            "step_progress".into(),
            vec![CompiledChoice::literal(if progress.is_empty() {
                "进行中"
            } else {
                progress
            })],
        );

        let focus = bag.get_str("focus_summary").unwrap_or("");
        transient_rules.insert(
            "focus_text".into(),
            vec![CompiledChoice::literal(if focus.is_empty() {
                "推进代码细节"
            } else {
                focus
            })],
        );

        let tool_sum = bag.get_str("tool_summary").unwrap_or("");
        transient_rules.insert(
            "tool_summary".into(),
            vec![CompiledChoice::literal(if tool_sum.is_empty() {
                "排查处理手头操作"
            } else {
                tool_sum
            })],
        );

        let turn_tools = bag.get_num("turn_tool_count").unwrap_or(0.0).round() as u32;
        transient_rules.insert(
            "turn_tools".into(),
            vec![CompiledChoice::literal(turn_tools.max(1).to_string())],
        );
        let active_sess = bag.get_num("active_sessions").unwrap_or(1.0).round() as u32;
        transient_rules.insert(
            "active_sess_num".into(),
            vec![CompiledChoice::literal(active_sess.max(1).to_string())],
        );
        let subagents = bag.get_num("subagent_count").unwrap_or(1.0).round() as u32;
        transient_rules.insert(
            "subagent_num".into(),
            vec![CompiledChoice::literal(subagents.max(1).to_string())],
        );
        let sess_mins = bag.get_num("session_mins").unwrap_or(0.0).round() as u32;
        transient_rules.insert(
            "session_mins".into(),
            vec![CompiledChoice::literal(format!("{sess_mins} 分钟"))],
        );
        let cat_zh = match bag.get_str("tool_category").unwrap_or("") {
            "reading" => "读代码",
            "writing" => "写代码",
            "running" => "跑命令",
            "searching" => "搜资料",
            "drawing" => "画图",
            "delegating" => "派分身",
            "compacting" => "压上下文",
            "asking" => "等你拍板",
            _ => "忙活",
        };
        transient_rules.insert("tool_cat_label".into(), vec![CompiledChoice::literal(cat_zh)]);

        Self {
            transient_rules,
            initial_vars,
        }
    }

    fn from_fact_bag_en(bag: &FactBag) -> Self {
        let mut transient_rules = HashMap::new();
        let mut initial_vars = HashMap::new();

        let file = bag.get_str("last_file").unwrap_or("");
        if !file.is_empty() {
            transient_rules.insert(
                "file_name".into(),
                vec![CompiledChoice::literal_rich(
                    format!(" {file} "),
                    1.0,
                    vec!["has:file".into()],
                )],
            );
            transient_rules.insert(
                "file_mention".into(),
                vec![
                    CompiledChoice::literal_rich(format!("{file}"), 2.0, vec!["has:file".into()]),
                    CompiledChoice::literal_rich(
                        format!("over in {file}"),
                        1.4,
                        vec!["has:file".into()],
                    ),
                    CompiledChoice::literal_rich(
                        format!("around {file}"),
                        1.1,
                        vec!["has:file".into()],
                    ),
                    CompiledChoice::literal(""),
                ],
            );
        } else {
            transient_rules.insert("file_name".into(), vec![CompiledChoice::literal("")]);
            transient_rules.insert("file_mention".into(), vec![CompiledChoice::literal("")]);
        }

        let cmd = bag.get_str("last_command").unwrap_or("");
        if !cmd.is_empty() {
            transient_rules.insert(
                "cmd_short".into(),
                vec![CompiledChoice::literal_rich(
                    format!("\"{cmd}\""),
                    1.0,
                    vec!["has:cmd".into()],
                )],
            );
        } else {
            transient_rules.insert(
                "cmd_short".into(),
                vec![
                    CompiledChoice::literal("this step"),
                    CompiledChoice::literal("the current run"),
                    CompiledChoice::literal("that command"),
                ],
            );
        }

        let streak = bag.get_num("error_streak").unwrap_or(0.0) as u32;
        transient_rules.insert(
            "err_count".into(),
            vec![CompiledChoice::literal(streak.max(1).to_string())],
        );

        let lang = bag.get_str("lang_stack").unwrap_or("unknown");
        let lang_label = match lang {
            "rust" => "Rust",
            "typescript" => "TypeScript",
            "python" => "Python",
            "go" => "Go",
            _ => "code",
        };
        transient_rules.insert("lang_label".into(), vec![CompiledChoice::literal(lang_label)]);
        initial_vars.insert("lang".into(), lang.to_string());

        let hour = bag.get_num("hour").unwrap_or(12.0) as u32;
        let time_choices = match hour {
            0..=4 => vec!["late at night,", "in the small hours,", "midnight shift,"],
            5..=8 => vec!["early morning,", "bright and early,", "morning shift,"],
            9..=11 => vec!["this morning,", "mid-morning,", "right now,"],
            12..=13 => vec!["around noon,", "lunchtime check-in,", "midday,"],
            14..=17 => vec!["tea time,", "this afternoon,", "right now,"],
            18..=21 => vec!["this evening,", "after dusk,", "evening session,"],
            _ => vec!["getting late,", "late shift,", "burning midnight oil,"],
        };
        let mut time_vec: Vec<CompiledChoice> = time_choices
            .into_iter()
            .map(|t| CompiledChoice::literal_rich(t, 1.0, vec!["t:time".into()]))
            .collect();
        time_vec.push(CompiledChoice::literal(""));
        transient_rules.insert("time_adverb".into(), time_vec);

        let ctx_str = match bag.get_num("ctx_pct") {
            Some(c) => format!("{}%", c.round() as i32),
            None => "—".to_string(),
        };
        transient_rules.insert("ctx_num".into(), vec![CompiledChoice::literal(ctx_str)]);
        let cache_pct = bag.get_num("cache_hit_pct").unwrap_or(0.0).round() as i32;
        transient_rules.insert(
            "cache_num".into(),
            vec![CompiledChoice::literal(format!("{cache_pct}%"))],
        );
        let quota_str = match bag.get_num("quota_pct") {
            Some(q) => format!("{}%", q.round() as i32),
            None => "—".to_string(),
        };
        transient_rules.insert(
            "quota_num".into(),
            vec![CompiledChoice::literal(quota_str)],
        );

        let combo = bag.get_num("headpat_combo").unwrap_or(1.0) as u32;
        transient_rules.insert(
            "pat_combo".into(),
            vec![CompiledChoice::literal(combo.to_string())],
        );

        let model_short = bag.get_str("model_short").unwrap_or("");
        let model_label = if model_short.is_empty() {
            "current model".to_string()
        } else {
            model_short.to_string()
        };
        transient_rules.insert(
            "model_label".into(),
            vec![CompiledChoice::literal(model_label)],
        );

        let proj = bag.get_str("project_name").unwrap_or("");
        transient_rules.insert(
            "project_name".into(),
            vec![CompiledChoice::literal(if proj.is_empty() {
                "this workspace".to_string()
            } else {
                format!("\"{proj}\"")
            })],
        );
        let project_choices = if proj.is_empty() {
            vec![CompiledChoice::literal("")]
        } else {
            vec![
                CompiledChoice::literal_rich(
                    format!("watching \"{proj}\", "),
                    1.2,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("over in \"{proj}\", "),
                    1.0,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("locked onto \"{proj}\", "),
                    1.0,
                    vec!["has:proj".into()],
                ),
                CompiledChoice::literal_rich(
                    format!("keeping tabs on \"{proj}\", "),
                    0.8,
                    vec!["has:proj".into()],
                ),
            ]
        };
        transient_rules.insert("project_clause".into(), project_choices);

        let total_k = bag.get_num("total_k").unwrap_or(0.0).round() as u64;
        transient_rules.insert(
            "ctx_k".into(),
            vec![CompiledChoice::literal(format!("{total_k}K"))],
        );

        let raw_reset = bag.get_str("quota_reset").unwrap_or("");
        let reset = localize_reset_label(raw_reset, Lang::En);
        transient_rules.insert(
            "quota_reset_str".into(),
            vec![CompiledChoice::literal(reset)],
        );
        let reset_clause = if reset.is_empty() {
            String::new()
        } else if reset.eq_ignore_ascii_case("soon") {
            " (resets soon)".to_string()
        } else {
            format!(" (resets in {reset})")
        };
        transient_rules.insert(
            "reset_clause".into(),
            vec![CompiledChoice::literal(reset_clause)],
        );

        let weekly_clause = bag
            .get_num("quota_weekly_pct")
            .map(|v| format!(", weekly {}% left", v.round() as i32))
            .unwrap_or_default();
        transient_rules.insert(
            "weekly_clause".into(),
            vec![CompiledChoice::literal(weekly_clause)],
        );

        let win_label = bag.get_str("quota_window").unwrap_or("5h");
        let is_weekly = win_label.eq_ignore_ascii_case("Wk");
        let quota_choices = match bag.get_num("quota_pct") {
            Some(v) => {
                let pct = v.round() as i32;
                if is_weekly {
                    vec![
                        CompiledChoice::literal(format!("weekly quota at {pct}%")),
                        CompiledChoice::literal(format!("{pct}% left in the weekly quota")),
                    ]
                } else {
                    vec![
                        CompiledChoice::literal(format!("5h quota at {pct}%")),
                        CompiledChoice::literal(format!("{pct}% left in the 5h window")),
                        CompiledChoice::literal(format!("5h tank sitting at {pct}%")),
                    ]
                }
            }
            None => {
                if is_weekly {
                    vec![CompiledChoice::literal("weekly quota pending")]
                } else {
                    vec![CompiledChoice::literal("5h quota pending")]
                }
            }
        };
        transient_rules.insert("quota_clause".into(), quota_choices);

        let sess = bag.get_str("session_title").unwrap_or("");
        let sess_val = if sess.is_empty() { "new session" } else { sess };
        transient_rules.insert(
            "session_title".into(),
            vec![CompiledChoice::literal(format!("\"{sess_val}\""))],
        );

        let step = bag.get_str("active_step").unwrap_or("");
        let step_choices = if step.is_empty() {
            vec![
                CompiledChoice::literal("this step"),
                CompiledChoice::literal("the current objective"),
            ]
        } else {
            vec![CompiledChoice::literal(format!("\"{step}\""))]
        };
        transient_rules.insert("active_step".into(), step_choices);

        let progress = bag.get_str("step_progress").unwrap_or("");
        transient_rules.insert(
            "step_progress".into(),
            vec![CompiledChoice::literal(if progress.is_empty() {
                "in progress"
            } else {
                progress
            })],
        );

        let focus = bag.get_str("focus_summary").unwrap_or("");
        transient_rules.insert(
            "focus_text".into(),
            vec![CompiledChoice::literal(if focus.is_empty() {
                "refining the details"
            } else {
                focus
            })],
        );

        let tool_sum = bag.get_str("tool_summary").unwrap_or("");
        let tool_en = if tool_sum.is_empty() {
            "handling the active step".to_string()
        } else {
            localize_live_status(tool_sum, Lang::En)
        };
        transient_rules.insert("tool_summary".into(), vec![CompiledChoice::literal(tool_en)]);

        let turn_tools = bag.get_num("turn_tool_count").unwrap_or(0.0).round() as u32;
        transient_rules.insert(
            "turn_tools".into(),
            vec![CompiledChoice::literal(turn_tools.max(1).to_string())],
        );
        let active_sess = bag.get_num("active_sessions").unwrap_or(1.0).round() as u32;
        transient_rules.insert(
            "active_sess_num".into(),
            vec![CompiledChoice::literal(active_sess.max(1).to_string())],
        );
        let subagents = bag.get_num("subagent_count").unwrap_or(1.0).round() as u32;
        transient_rules.insert(
            "subagent_num".into(),
            vec![CompiledChoice::literal(subagents.max(1).to_string())],
        );
        let sess_mins = bag.get_num("session_mins").unwrap_or(0.0).round() as u32;
        transient_rules.insert(
            "session_mins".into(),
            vec![CompiledChoice::literal(format!("{sess_mins}m"))],
        );
        let cat_en = match bag.get_str("tool_category").unwrap_or("") {
            "reading" => "reading code",
            "writing" => "writing code",
            "running" => "running commands",
            "searching" => "searching",
            "drawing" => "drawing",
            "delegating" => "delegating",
            "compacting" => "compacting",
            "asking" => "waiting on you",
            _ => "working",
        };
        transient_rules.insert("tool_cat_label".into(), vec![CompiledChoice::literal(cat_en)]);

        Self {
            transient_rules,
            initial_vars,
        }
    }
}

pub struct ExpansionCtx<'a, R: Rng> {
    static_grammar: &'a HashMap<String, Vec<CompiledChoice>>,
    request: &'a GrammarRequest,
    recent_templates: Option<&'a HashMap<String, usize>>,
    scopes: Vec<HashMap<String, String>>,
    pub used_tags: HashSet<String>,
    pub used_templates: HashSet<String>,
    pub last_mood: Option<String>,
    rng: &'a mut R,
}

impl<'a, R: Rng> ExpansionCtx<'a, R> {
    #[cfg(test)]
    pub fn new(
        static_grammar: &'a HashMap<String, Vec<CompiledChoice>>,
        request: &'a GrammarRequest,
        rng: &'a mut R,
    ) -> Self {
        Self {
            static_grammar,
            request,
            recent_templates: None,
            scopes: vec![request.initial_vars.clone()],
            used_tags: HashSet::new(),
            used_templates: HashSet::new(),
            last_mood: None,
            rng,
        }
    }

    pub fn new_with_history(
        static_grammar: &'a HashMap<String, Vec<CompiledChoice>>,
        request: &'a GrammarRequest,
        recent_templates: &'a HashMap<String, usize>,
        rng: &'a mut R,
    ) -> Self {
        Self {
            static_grammar,
            request,
            recent_templates: Some(recent_templates),
            scopes: vec![request.initial_vars.clone()],
            used_tags: HashSet::new(),
            used_templates: HashSet::new(),
            last_mood: None,
            rng,
        }
    }

    #[cfg(test)]
    pub fn expand_symbol(&mut self, symbol: &str, depth: usize) -> String {
        self.expand_symbol_opt(symbol, depth).unwrap_or_default()
    }

    pub fn expand_symbol_opt(&mut self, symbol: &str, depth: usize) -> Option<String> {
        if depth >= MAX_DEPTH {
            return Some(String::new());
        }
        let choices = self
            .request
            .transient_rules
            .get(symbol)
            .or_else(|| self.static_grammar.get(symbol));

        let Some(choices) = choices else {
            return Some(String::new());
        };
        if choices.is_empty() {
            return Some(String::new());
        }

        let (chosen_idx, choice) = self.pick_choice(symbol, choices)?;

        let fingerprint = format!("{symbol}#{chosen_idx}");
        self.used_templates.insert(fingerprint);
        for tag in &choice.tags {
            self.used_tags.insert(tag.clone());
        }

        self.scopes.push(HashMap::new());
        let out = self.eval_nodes_opt(&choice.template.nodes, depth + 1);
        self.scopes.pop();
        out
    }

    fn eval_nodes_opt(&mut self, nodes: &[TemplateNode], depth: usize) -> Option<String> {
        if depth >= MAX_DEPTH {
            return Some(String::new());
        }
        let mut out = String::new();
        for node in nodes {
            match node {
                TemplateNode::Text(s) => out.push_str(s),
                TemplateNode::Var(key) => {
                    if let Some(val) = self.lookup_var(key) {
                        out.push_str(val);
                    }
                }
                TemplateNode::Symbol(segments) => {
                    let sym_name = self.resolve_segments(segments);
                    let expanded = self.expand_symbol_opt(&sym_name, depth + 1)?;
                    out.push_str(&expanded);
                }
                TemplateNode::Assign { var, value } => {
                    let evaluated = self.eval_nodes_opt(value, depth + 1)?;
                    if var == "mood" {
                        self.last_mood = Some(evaluated.clone());
                    }
                    if let Some(frame) = self.scopes.last_mut() {
                        frame.insert(var.clone(), evaluated);
                    }
                }
            }
        }
        Some(out)
    }

    fn resolve_segments(&self, segments: &[SymSegment]) -> String {
        let mut out = String::new();
        for seg in segments {
            match seg {
                SymSegment::Literal(lit) => out.push_str(lit),
                SymSegment::Var(key) => {
                    if let Some(val) = self.lookup_var(key) {
                        out.push_str(val);
                    }
                }
            }
        }
        out
    }

    fn lookup_var(&self, key: &str) -> Option<&str> {
        for frame in self.scopes.iter().rev() {
            if let Some(v) = frame.get(key) {
                return Some(v.as_str());
            }
        }
        None
    }

    fn pick_choice<'b>(
        &mut self,
        sym: &str,
        choices: &'b [CompiledChoice],
    ) -> Option<(usize, &'b CompiledChoice)> {
        let mut eligible: Vec<(usize, &'b CompiledChoice, usize)> = Vec::new();
        for (idx, c) in choices.iter().enumerate() {
            let req_ok = c.requires_tags.iter().all(|t| self.used_tags.contains(t));
            let forbid_ok = c.forbids_tags.iter().all(|t| !self.used_tags.contains(t));
            if !req_ok || !forbid_ok {
                continue;
            }
            let tag_hits = c
                .tags
                .iter()
                .filter(|t| self.used_tags.contains(*t))
                .count();
            let tpl_hit = usize::from(self.used_templates.contains(&format!("{sym}#{idx}")));
            eligible.push((idx, c, tag_hits * 2 + tpl_hit));
        }

        if eligible.is_empty() {
            return None;
        }

        let min_penalty = eligible.iter().map(|x| x.2).min().unwrap_or(0);
        let best: Vec<(usize, &'b CompiledChoice)> = eligible
            .into_iter()
            .filter(|x| x.2 == min_penalty)
            .map(|(i, c, _)| (i, c))
            .collect();

        let eff_weight = |idx: usize, c: &CompiledChoice| -> f32 {
            let sym_key = format!("{sym}#{idx}");
            let hits = self
                .recent_templates
                .and_then(|m| m.get(&sym_key))
                .copied()
                .unwrap_or(0);
            let decay = 0.08_f32.powi(hits.min(5) as i32);
            c.weight.max(0.01) * decay
        };

        let total_w: f32 = best.iter().map(|(i, c)| eff_weight(*i, c)).sum();
        if total_w <= 0.0 {
            return best.first().copied();
        }
        let mut pick = self.rng.gen_range(0.0..total_w);
        for (idx, c) in &best {
            let w = eff_weight(*idx, c);
            if pick <= w {
                return Some((*idx, *c));
            }
            pick -= w;
        }
        best.last().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn scoped_mood_routing_transient_rules_and_anti_echo_work() {
        let mut raw = HashMap::new();
        raw.insert("pick_mood".into(), vec![ChoiceDef::plain("tsun")]);
        raw.insert(
            "root".into(),
            vec![ChoiceDef::plain(
                "[mood=#pick_mood#]#opener_${mood}#，#file_mention##tail_${mood}#！",
            )],
        );
        raw.insert(
            "opener_tsun".into(),
            vec![ChoiceDef::rich("刚才", 1.0, vec!["t:recent".into()])],
        );
        raw.insert(
            "tail_tsun".into(),
            vec![
                ChoiceDef::rich("你刚才又乱改了", 10.0, vec!["t:recent".into()]),
                ChoiceDef::rich("这次居然一次过了", 1.0, vec!["t:praise".into()]),
            ],
        );

        let grammar = compile_and_validate_grammar(&["root"], &raw).unwrap();
        let mut req = GrammarRequest::default();
        req.transient_rules
            .insert("file_mention".into(), vec![CompiledChoice::literal("main.rs")]);

        let mut rng = StdRng::seed_from_u64(7);
        let mut ctx = ExpansionCtx::new(&grammar, &req, &mut rng);
        let raw_out = ctx.expand_symbol("root", 0);

        assert_eq!(raw_out, "刚才，main.rs这次居然一次过了！");
    }

    #[test]
    fn parser_handles_escapes_plain_vars_whitespace_assign_and_literal_hashes() {
        let ast = parse_template(
            r"[mood = #pick#]C# #1 [ui.theme] \#raw\# \${kept} ${mood} #sym_${mood}#",
        )
        .unwrap();
        assert_eq!(
            ast.nodes,
            vec![
                TemplateNode::Assign {
                    var: "mood".into(),
                    value: vec![TemplateNode::Symbol(vec![SymSegment::Literal("pick".into())])],
                },
                TemplateNode::Text("C# #1 [ui.theme] #raw# ${kept} ".into()),
                TemplateNode::Var("mood".into()),
                TemplateNode::Text(" ".into()),
                TemplateNode::Symbol(vec![
                    SymSegment::Literal("sym_".into()),
                    SymSegment::Var("mood".into()),
                ]),
            ]
        );
    }

    #[test]
    fn parser_rejects_malformed_directives_and_unclosed_refs() {
        assert!(parse_template("[mood=tsun 忘了闭合").is_err());
        assert!(parse_template("坏掉的变量 ${mood").is_err());
        assert!(parse_template("空变量 ${}").is_err());
        assert!(parse_template("未闭合符号 #broken_sym").is_err());
        assert!(parse_template("非法符号 #bad!sym#").is_err());
    }

    #[test]
    fn runtime_transient_data_is_immune_to_template_injection() {
        let mut raw = HashMap::new();
        raw.insert(
            "root".into(),
            vec![ChoiceDef::plain("正在跑 #cmd_short#，标题 #session_title#")],
        );
        let grammar = compile_and_validate_grammar(&["root"], &raw).unwrap();

        let mut scalars = HashMap::new();
        scalars.insert(
            "last_command".into(),
            "[mood=bad] #root# ${lang} $ErrorActionPreference".into(),
        );
        scalars.insert(
            "session_title".into(),
            "[ui.theme] C# #cmd_short# ${var}".into(),
        );
        let bag = FactBag {
            scalars,
            numbers: HashMap::new(),
        };

        let req = GrammarRequest::from_fact_bag(&bag);
        let mut rng = StdRng::seed_from_u64(1);
        let mut ctx = ExpansionCtx::new(&grammar, &req, &mut rng);
        let out = ctx.expand_symbol("root", 0);

        assert_eq!(
            out,
            "正在跑 「[mood=bad] #root# ${lang} $ErrorActionPreference」，标题 「[ui.theme] C# #cmd_short# ${var}」"
        );
        assert!(!out.contains('`'));
    }

    #[test]
    fn validator_catches_undefined_static_and_parameterized_symbols() {
        let mut bad_static = HashMap::new();
        bad_static.insert("root".into(), vec![ChoiceDef::plain("#does_not_exist#")]);
        assert!(compile_and_validate_grammar(&["root"], &bad_static).is_err());

        let mut bad_param = HashMap::new();
        bad_param.insert("root".into(), vec![ChoiceDef::plain("#opner_${mood}#")]);
        bad_param.insert("opener_tsun".into(), vec![ChoiceDef::plain("hi")]);
        assert!(compile_and_validate_grammar(&["root"], &bad_param).is_err());
    }

    #[test]
    fn pick_choice_returns_none_when_all_fail_filters_and_missing_quota_is_dash() {
        let mut raw = HashMap::new();
        raw.insert(
            "root".into(),
            vec![ChoiceDef::Rich {
                text: "filtered".into(),
                weight: 1.0,
                tags: Vec::new(),
                requires_tags: vec!["never_set".into()],
                forbids_tags: Vec::new(),
            }],
        );
        let grammar = compile_and_validate_grammar(&["root"], &raw).unwrap();
        let empty_bag = FactBag {
            scalars: HashMap::new(),
            numbers: HashMap::new(),
        };
        let req = GrammarRequest::from_fact_bag(&empty_bag);
        let mut rng = StdRng::seed_from_u64(7);
        let mut ctx = ExpansionCtx::new(&grammar, &req, &mut rng);
        assert!(ctx.pick_choice("root", &grammar["root"]).is_none());

        let mut qraw = HashMap::new();
        qraw.insert("root".into(), vec![ChoiceDef::plain("Q:#quota_num#")]);
        let qgrammar = compile_and_validate_grammar(&["root"], &qraw).unwrap();
        let qreq = GrammarRequest::from_fact_bag(&empty_bag);
        let mut qrng = StdRng::seed_from_u64(7);
        let mut qctx = ExpansionCtx::new(&qgrammar, &qreq, &mut qrng);
        assert_eq!(qctx.expand_symbol("root", 0), "Q:—");

        // Nested sub-symbol failing tag filters aborts expansion instead of splicing empty string
        let mut nraw = HashMap::new();
        nraw.insert("root".into(), vec![ChoiceDef::plain("err: #sub#")]);
        nraw.insert(
            "sub".into(),
            vec![ChoiceDef::Rich {
                text: "never".into(),
                weight: 1.0,
                tags: Vec::new(),
                requires_tags: vec!["missing".into()],
                forbids_tags: Vec::new(),
            }],
        );
        let ngrammar = compile_and_validate_grammar(&["root"], &nraw).unwrap();
        let mut nctx = ExpansionCtx::new(&ngrammar, &qreq, &mut qrng);
        assert!(nctx.expand_symbol_opt("root", 0).is_none());

        // Unknown ctx_pct -> "—" and weekly quota_window uses weekly wording
        let mut wscalars = HashMap::new();
        wscalars.insert("quota_window".into(), "Wk".into());
        let mut wnums = HashMap::new();
        wnums.insert("quota_pct".into(), 42.0);
        let wbag = FactBag {
            scalars: wscalars,
            numbers: wnums,
        };
        let mut c_raw = HashMap::new();
        c_raw.insert("root".into(), vec![ChoiceDef::plain("#ctx_num#|#quota_clause#")]);
        let cgrammar = compile_and_validate_grammar(&["root"], &c_raw).unwrap();
        let creq_zh = GrammarRequest::from_fact_bag_for_lang(&wbag, Lang::Zh);
        let mut cctx_zh = ExpansionCtx::new(&cgrammar, &creq_zh, &mut qrng);
        let out_zh = cctx_zh.expand_symbol("root", 0);
        assert!(out_zh.starts_with("—|"), "got {out_zh}");
        assert!(!out_zh.contains("5h") && !out_zh.contains("五小时"), "got {out_zh}");
        let creq_en = GrammarRequest::from_fact_bag_for_lang(&wbag, Lang::En);
        let mut cctx_en = ExpansionCtx::new(&cgrammar, &creq_en, &mut qrng);
        let out_en = cctx_en.expand_symbol("root", 0);
        assert!(out_en.starts_with("—|"), "got {out_en}");
        assert!(out_en.contains("weekly"), "got {out_en}");
    }
}
