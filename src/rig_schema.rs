use crate::i18n::Lang;
use crate::pack_source::PackSource;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub name_i18n: HashMap<String, String>,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_rig_rel")]
    pub rig: String,
    #[serde(default = "default_icon_rel")]
    pub icon: String,
    #[serde(default)]
    pub dialogue: Option<String>,
    #[serde(default)]
    pub dialogue_i18n: HashMap<String, String>,
}

impl PackManifest {
    pub fn display_name(&self, lang: Lang) -> &str {
        self.name_i18n
            .get(lang.code())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.name)
    }

    pub fn dialogue_for(&self, lang: Lang) -> Option<&str> {
        self.dialogue_i18n
            .get(lang.code())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .or(self.dialogue.as_deref())
    }

    pub fn dialogue_candidates(&self, lang: Lang) -> Vec<String> {
        let mut out = Vec::new();
        let mut push_unique = |rel: &str| {
            let trimmed = rel.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        };
        if let Some(p) = self.dialogue_i18n.get(lang.code()) {
            push_unique(p);
        }
        if let Some(d) = self.dialogue.as_deref() {
            push_unique(d);
        }
        let mut keys: Vec<_> = self.dialogue_i18n.keys().collect();
        keys.sort();
        for k in keys {
            push_unique(&self.dialogue_i18n[k]);
        }
        out
    }
}

fn default_rig_rel() -> String {
    "rig.toml".into()
}

fn default_icon_rel() -> String {
    "icon.png".into()
}

#[derive(Debug, Clone)]
pub struct PackEntry {
    pub manifest: PackManifest,
    pub dir: PathBuf,
    #[allow(dead_code)]
    pub is_zip: bool,
}

pub fn load_pack_manifest(source: &PackSource) -> Result<PackManifest, String> {
    let raw = source.read_to_string("pack.toml")?;
    toml::from_str::<PackManifest>(&raw)
        .map_err(|e| format!("parse pack.toml in {}: {e}", source.path().display()))
}

pub fn resolve_rig_rel(source: &PackSource, manifest: Option<&PackManifest>) -> String {
    if let Some(m) = manifest {
        let trimmed = m.rig.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(m) = load_pack_manifest(source) {
        let trimmed = m.rig.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "rig.toml".to_string()
}

#[cfg(test)]
pub fn discover_packs(packs_root: &std::path::Path) -> Vec<PackEntry> {
    discover_packs_in(&[packs_root.to_path_buf()])
}

pub fn discover_packs_in(search_dirs: &[PathBuf]) -> Vec<PackEntry> {
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    for packs_root in search_dirs {
        let Ok(entries) = fs::read_dir(packs_root) else {
            continue;
        };
        let mut zip_paths = Vec::new();
        let mut dir_paths = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            {
                zip_paths.push(path);
            } else if path.is_dir() {
                dir_paths.push(path);
            }
        }
        zip_paths.sort();
        dir_paths.sort();

        for zip_path in zip_paths {
            let Ok(source) = PackSource::open(&zip_path) else {
                continue;
            };
            if let Ok(manifest) = load_pack_manifest(&source) {
                if seen_ids.insert(manifest.id.clone()) {
                    out.push(PackEntry {
                        manifest,
                        dir: zip_path,
                        is_zip: true,
                    });
                }
            }
        }

        for dir in dir_paths {
            let Ok(source) = PackSource::open(&dir) else {
                continue;
            };
            if let Ok(manifest) = load_pack_manifest(&source) {
                if seen_ids.insert(manifest.id.clone()) {
                    out.push(PackEntry {
                        manifest,
                        dir,
                        is_zip: false,
                    });
                }
            }
        }
    }

    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshRigConfig {
    pub rig_json: String,
    #[serde(default = "default_mesh_art_prefix")]
    pub art_prefix: String,
    #[serde(default)]
    pub winter_rig_json: Option<String>,
    #[serde(default)]
    pub winter_art_prefix: Option<String>,
    #[serde(default = "default_mesh_stage_w")]
    pub stage_w: f32,
    #[serde(default = "default_mesh_stage_h")]
    pub stage_h: f32,
    #[serde(default = "default_mesh_target_height")]
    pub target_height: f32,
}

fn default_mesh_art_prefix() -> String {
    "art/".into()
}

fn default_mesh_stage_w() -> f32 {
    700.0
}

fn default_mesh_stage_h() -> f32 {
    640.0
}

fn default_mesh_target_height() -> f32 {
    210.0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PartTransformOverride {
    #[serde(default)]
    pub anchor: Option<[f32; 2]>,
    #[serde(default)]
    pub offset: Option<[f32; 2]>,
    /// Additive offset nudge applied to both standing and sitting rigs without clobbering base offsets.
    #[serde(default)]
    pub offset_delta: Option<[f32; 2]>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub scale_y: Option<f32>,
    #[serde(default)]
    pub base_angle_deg: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPartTransform {
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub scale: f32,
    pub scale_y: f32,
    pub base_angle_deg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OutfitSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub name_i18n: HashMap<String, String>,
    /// Case-insensitive model keywords matched against active `model_short` / `model_family` in Auto mode.
    #[serde(default)]
    pub match_models: Vec<String>,
    /// Map from part `id` (standing or sitting) to replacement texture path.
    #[serde(default)]
    pub parts: HashMap<String, String>,
    /// Optional per-part transform overrides (`scale`, `scale_y`, `anchor`, `offset`, `offset_delta`, `base_angle_deg`).
    #[serde(default)]
    pub part_overrides: HashMap<String, PartTransformOverride>,
    /// Map from expression key (`smile`, `blink`, ...) to replacement texture path.
    #[serde(default)]
    pub expressions: HashMap<String, String>,
    /// Map from pose key (`drag`, `lie_window`, `sleep_corner`, ...) to replacement texture path.
    #[serde(default)]
    pub poses: HashMap<String, String>,
    /// Optional UI theme color overrides layered on top of `[ui.theme]`.
    #[serde(default)]
    pub ui_theme: Option<UiThemeConfig>,
}

impl OutfitSpec {
    pub fn display_name(&self, lang: Lang) -> &str {
        self.name_i18n
            .get(lang.code())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.name)
    }

    pub fn matches_model(&self, model_short: &str, model_family: &str) -> bool {
        let short_l = model_short.trim().to_ascii_lowercase();
        let fam_l = model_family.trim().to_ascii_lowercase();
        if short_l.is_empty() && fam_l.is_empty() {
            return false;
        }
        self.match_models.iter().any(|needle| {
            let n = needle.trim().to_ascii_lowercase();
            !n.is_empty()
                && ((!short_l.is_empty() && (short_l == n || short_l.contains(&n)))
                    || (!fam_l.is_empty() && (fam_l == n || fam_l.contains(&n))))
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RigConfig {
    pub version: u32,
    #[serde(default = "default_canvas_dim")]
    pub canvas_width: f32,
    #[serde(default = "default_canvas_dim")]
    pub canvas_height: f32,
    #[serde(default = "default_one")]
    pub hit_scale_ref: f32,
    #[serde(default)]
    pub bones: BonesConfig,
    #[serde(default)]
    pub sit_bones: Option<BonesConfig>,
    #[serde(default)]
    pub parts: Vec<PartSpec>,
    #[serde(default)]
    pub sit_parts: Vec<PartSpec>,
    #[serde(default)]
    pub expressions: HashMap<String, String>,
    #[serde(default)]
    pub poses: HashMap<String, PoseSpec>,
    #[serde(default)]
    pub props: HashMap<String, String>,
    #[serde(default)]
    pub mesh_rig: Option<MeshRigConfig>,
    #[serde(default)]
    pub ui: Option<UiAssetsConfig>,
    #[serde(default)]
    pub outfits: Vec<OutfitSpec>,
}

impl RigConfig {
    #[allow(dead_code)]
    pub fn is_mesh_rig(&self) -> bool {
        self.mesh_rig.is_some()
    }

    pub fn has_winter_outfit(&self) -> bool {
        self.mesh_rig
            .as_ref()
            .and_then(|m| m.winter_rig_json.as_ref())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn has_named_outfits(&self) -> bool {
        !self.outfits.is_empty()
    }

    pub fn has_outfits(&self) -> bool {
        self.has_winter_outfit() || self.has_named_outfits()
    }

    pub fn find_outfit(&self, id: &str) -> Option<&OutfitSpec> {
        self.outfits
            .iter()
            .find(|o| o.id.eq_ignore_ascii_case(id))
    }

    pub fn match_outfit_for_model(&self, model_short: &str, model_family: &str) -> Option<&OutfitSpec> {
        self.outfits
            .iter()
            .find(|o| o.matches_model(model_short, model_family))
    }

    pub fn resolved_ui_theme_for_outfit(&self, outfit_id: &str) -> Option<UiThemeConfig> {
        let base = self.ui.as_ref().and_then(|u| u.theme.as_ref());
        let overlay = self
            .find_outfit(outfit_id)
            .and_then(|o| o.ui_theme.as_ref());
        match (base, overlay) {
            (Some(b), Some(ov)) => Some(b.merged_with(ov)),
            (Some(b), None) => Some(b.clone()),
            (None, Some(ov)) => Some(ov.clone()),
            (None, None) => None,
        }
    }

    pub fn resolved_part_transform(
        &self,
        part: &PartSpec,
        outfit_id: &str,
    ) -> ResolvedPartTransform {
        let base_scale_y = part.scale_y.unwrap_or(part.scale);
        let Some(ov) = self
            .find_outfit(outfit_id)
            .and_then(|o| o.part_overrides.get(&part.id))
        else {
            return ResolvedPartTransform {
                anchor: part.anchor,
                offset: part.offset,
                scale: part.scale,
                scale_y: base_scale_y,
                base_angle_deg: part.base_angle_deg,
            };
        };
        let base_offset = ov.offset.unwrap_or(part.offset);
        let delta = ov.offset_delta.unwrap_or([0.0, 0.0]);
        let scale = ov.scale.unwrap_or(part.scale);
        let scale_y = ov
            .scale_y
            .unwrap_or_else(|| if ov.scale.is_some() { scale } else { base_scale_y });
        ResolvedPartTransform {
            anchor: ov.anchor.unwrap_or(part.anchor),
            offset: [base_offset[0] + delta[0], base_offset[1] + delta[1]],
            scale,
            scale_y,
            base_angle_deg: ov.base_angle_deg.unwrap_or(part.base_angle_deg),
        }
    }
}

fn default_canvas_dim() -> f32 {
    512.0
}

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UiAssetsConfig {
    pub bubble_frame: String,
    pub hud_frame: String,
    pub menu_frame: String,
    pub icon_pat: String,
    pub icon_agy: String,
    pub icon_hud: String,
    pub icon_sleep: String,
    #[serde(default)]
    pub icon_stay: Option<String>,
    #[serde(default)]
    pub badge_effort_frame: Option<String>,
    #[serde(default)]
    pub status_working: Option<String>,
    #[serde(default)]
    pub status_done: Option<String>,
    #[serde(default)]
    pub status_wait: Option<String>,
    #[serde(default)]
    pub theme: Option<UiThemeConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UiThemeConfig {
    #[serde(default)]
    pub bubble_text: Option<String>,
    #[serde(default)]
    pub bubble_tail_fill: Option<String>,
    #[serde(default)]
    pub bubble_tail_border: Option<String>,
    #[serde(default)]
    pub hud_title: Option<String>,
    #[serde(default)]
    pub hud_primary: Option<String>,
    #[serde(default)]
    pub hud_secondary: Option<String>,
    #[serde(default)]
    pub hud_status_active: Option<String>,
    #[serde(default)]
    pub hud_ctx_accent: Option<String>,
    #[serde(default)]
    pub hud_quota_accent: Option<String>,
    #[serde(default)]
    pub accent_border: Option<String>,
    #[serde(default)]
    pub menu_tile_bg: Option<String>,
    #[serde(default)]
    pub menu_tile_hover: Option<String>,
    #[serde(default)]
    pub menu_tile_active: Option<String>,
    #[serde(default)]
    pub menu_text: Option<String>,
    #[serde(default)]
    pub ring_ctx: Option<String>,
    #[serde(default)]
    pub ring_cache: Option<String>,
    #[serde(default)]
    pub ring_quota: Option<String>,
    #[serde(default)]
    pub ring_warn: Option<String>,
    #[serde(default)]
    pub ring_crit: Option<String>,
}

impl UiThemeConfig {
    pub fn merged_with(&self, overlay: &UiThemeConfig) -> UiThemeConfig {
        UiThemeConfig {
            bubble_text: overlay.bubble_text.clone().or_else(|| self.bubble_text.clone()),
            bubble_tail_fill: overlay
                .bubble_tail_fill
                .clone()
                .or_else(|| self.bubble_tail_fill.clone()),
            bubble_tail_border: overlay
                .bubble_tail_border
                .clone()
                .or_else(|| self.bubble_tail_border.clone()),
            hud_title: overlay.hud_title.clone().or_else(|| self.hud_title.clone()),
            hud_primary: overlay.hud_primary.clone().or_else(|| self.hud_primary.clone()),
            hud_secondary: overlay.hud_secondary.clone().or_else(|| self.hud_secondary.clone()),
            hud_status_active: overlay
                .hud_status_active
                .clone()
                .or_else(|| self.hud_status_active.clone()),
            hud_ctx_accent: overlay.hud_ctx_accent.clone().or_else(|| self.hud_ctx_accent.clone()),
            hud_quota_accent: overlay
                .hud_quota_accent
                .clone()
                .or_else(|| self.hud_quota_accent.clone()),
            accent_border: overlay.accent_border.clone().or_else(|| self.accent_border.clone()),
            menu_tile_bg: overlay.menu_tile_bg.clone().or_else(|| self.menu_tile_bg.clone()),
            menu_tile_hover: overlay
                .menu_tile_hover
                .clone()
                .or_else(|| self.menu_tile_hover.clone()),
            menu_tile_active: overlay
                .menu_tile_active
                .clone()
                .or_else(|| self.menu_tile_active.clone()),
            menu_text: overlay.menu_text.clone().or_else(|| self.menu_text.clone()),
            ring_ctx: overlay.ring_ctx.clone().or_else(|| self.ring_ctx.clone()),
            ring_cache: overlay.ring_cache.clone().or_else(|| self.ring_cache.clone()),
            ring_quota: overlay.ring_quota.clone().or_else(|| self.ring_quota.clone()),
            ring_warn: overlay.ring_warn.clone().or_else(|| self.ring_warn.clone()),
            ring_crit: overlay.ring_crit.clone().or_else(|| self.ring_crit.clone()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BonesConfig {
    pub root_pos: [f32; 2],
    pub torso_offset: [f32; 2],
    pub head_offset: [f32; 2],
}

impl Default for BonesConfig {
    fn default() -> Self {
        Self {
            root_pos: [256.0, 300.0],
            torso_offset: [0.0, 0.0],
            head_offset: [0.0, -56.0],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpringParams {
    pub freq: f32,
    pub damping: f32,
    pub response: f32,
    pub max_angle_deg: f32,
    #[serde(default)]
    pub velocity_gain: f32,
}

impl Default for SpringParams {
    fn default() -> Self {
        Self {
            freq: 2.2,
            damping: 0.45,
            response: 0.8,
            max_angle_deg: 12.0,
            velocity_gain: 0.004,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoneParent {
    Root,
    Torso,
    Head,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartSpec {
    pub id: String,
    pub texture: String,
    pub parent: BoneParent,
    pub z_order: i32,
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub scale: f32,
    #[serde(default)]
    pub scale_y: Option<f32>,
    #[serde(default)]
    pub base_angle_deg: f32,
    #[serde(default)]
    pub spring: Option<SpringParams>,
    #[serde(default)]
    pub is_expression_plate: bool,
    #[serde(default)]
    pub anim_role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PoseSpec {
    pub texture: String,
    pub scale: f32,
    pub anchor: [f32; 2],
    pub seat_y_ratio: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_packs_handles_dirs_zips_and_deduplication() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_zip_discover_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let pack_dir = dir.join("demo-pack");
        fs::create_dir_all(&pack_dir).unwrap();
        let manifest = PackManifest {
            id: "demo-pack".into(),
            name: "Demo Pack".into(),
            version: "0.2.0".into(),
            author: "tester".into(),
            rig: "rig.toml".into(),
            icon: "icon.png".into(),
            dialogue: Some("dialogue/zh_cn_hakimi.toml".into()),
            name_i18n: HashMap::new(),
            dialogue_i18n: HashMap::new(),
        };
        fs::write(
            pack_dir.join("pack.toml"),
            toml::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let dir_only = discover_packs(&dir);
        assert_eq!(dir_only.len(), 1);
        assert_eq!(dir_only[0].manifest.id, "demo-pack");
        assert!(!dir_only[0].is_zip);

        let zip_path = dir.join("demo-pack.zip");
        crate::pack_source::write_dir_to_zip(&pack_dir, &zip_path).unwrap();

        let non_pack_zip = dir.join("random_notes.zip");
        fs::write(
            &non_pack_zip,
            crate::pack_source::build_test_zip(&[("readme.txt", b"hello", 0)]),
        )
        .unwrap();

        let found = discover_packs(&dir);
        assert_eq!(found.len(), 1);
        assert!(found[0].is_zip, "zip pack should be preferred when deduplicating");
        assert_eq!(found[0].dir, zip_path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_zip_packs_expose_i18n_manifests_and_rig_metadata() {
        let packs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs");

        let wuning_zip = packs_dir.join("wuning-silver-palace.zip");
        let wuning_src = PackSource::open(&wuning_zip).expect("wuning zip must open");
        let wuning_manifest = load_pack_manifest(&wuning_src).expect("wuning manifest must load");
        assert_eq!(wuning_manifest.id, "wuning-silver-palace");
        assert_eq!(wuning_manifest.name, "雾宁（白银之城）");
        assert_eq!(wuning_manifest.display_name(Lang::En), "Wuning (Silver Palace)");
        assert_eq!(
            wuning_manifest.dialogue_for(Lang::En),
            Some("dialogue/en_wuning.toml")
        );

        let wuning_raw = wuning_src.read_to_string("rig.toml").expect("read wuning rig.toml");
        let wuning_rig: RigConfig = toml::from_str(&wuning_raw).expect("parse wuning rig.toml");
        assert!(
            wuning_rig.sit_parts.iter().any(|p| p.id == "sit_body_crossed"),
            "sit_parts must contain sit_body_crossed"
        );
        assert!(
            wuning_rig.sit_parts.iter().all(|p| p.id != "cloak_back"),
            "sit_parts must exclude standing cloak_back"
        );
        for key in ["wrench", "quill_pad", "magnifier", "teacup"] {
            assert!(
                wuning_rig.props.contains_key(key),
                "missing prop '{key}' in wuning rig"
            );
        }
        assert!(
            wuning_rig.ui.as_ref().and_then(|u| u.theme.as_ref()).is_some(),
            "wuning UI theme must be configured"
        );

        let chibi_zip = packs_dir.join("gemini-chibi.zip");
        let chibi_src = PackSource::open(&chibi_zip).expect("gemini-chibi zip must open");
        let chibi_manifest = load_pack_manifest(&chibi_src).expect("gemini-chibi manifest must load");
        assert_eq!(chibi_manifest.id, "gemini-chibi");
        assert_eq!(chibi_manifest.display_name(Lang::Zh), "哈基米");
        assert_eq!(chibi_manifest.display_name(Lang::En), "gemini-chan (Hakimi)");
        assert_eq!(
            chibi_manifest.dialogue_for(Lang::Zh),
            Some("dialogue/zh_cn_hakimi.toml")
        );
        assert_eq!(
            chibi_manifest.dialogue_for(Lang::En),
            Some("dialogue/en_hakimi.toml")
        );

        let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("en_hakimi.toml");
        let mut engine = crate::dialogue::DialogueEngine::load_from_pack_for_lang(
            &chibi_src,
            chibi_manifest.dialogue_for(Lang::En),
            None,
            &fallback,
            Lang::En,
        )
        .expect("DialogueEngine must load English dialogue from gemini-chibi zip");
        let bag = crate::state::FactAggregator::new().snapshot("SessionStart");
        let utt = engine.generate(&bag, true).expect("SessionStart reply");
        assert!(utt.text.is_ascii(), "expected English reply, got: {}", utt.text);
    }

    #[test]
    fn rig_has_winter_outfit_only_when_declared() {
        let packs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs");
        for (zip_name, expected) in [
            ("gemini-chibi.zip", false),
            ("wuning-silver-palace.zip", false),
        ] {
            let src = PackSource::open(&packs_dir.join(zip_name)).expect("open pack zip");
            let raw = src.read_to_string("rig.toml").expect("read rig.toml");
            let rig: RigConfig = toml::from_str(&raw).expect("parse rig.toml");
            assert_eq!(rig.has_winter_outfit(), expected, "pack {zip_name}");
        }

        let synthetic_winter = RigConfig {
            version: 3,
            canvas_width: 512.0,
            canvas_height: 512.0,
            hit_scale_ref: 1.0,
            bones: BonesConfig {
                root_pos: [256.0, 256.0],
                torso_offset: [0.0, 0.0],
                head_offset: [0.0, 0.0],
            },
            sit_bones: None,
            parts: Vec::new(),
            sit_parts: Vec::new(),
            expressions: HashMap::new(),
            poses: HashMap::new(),
            props: HashMap::new(),
            mesh_rig: Some(MeshRigConfig {
                rig_json: "art/rig.json".into(),
                art_prefix: "art/".into(),
                winter_rig_json: Some("art/winter/rig.json".into()),
                winter_art_prefix: Some("art/winter/".into()),
                stage_w: 700.0,
                stage_h: 640.0,
                target_height: 210.0,
            }),
            ui: None,
            outfits: Vec::new(),
        };
        assert!(synthetic_winter.has_winter_outfit());
    }

    #[test]
    fn resolve_rig_rel_respects_custom_manifest_rig() {
        let zip_bytes = crate::pack_source::build_test_zip(&[
            (
                "pack.toml",
                b"id = \"custom\"\nname = \"C\"\nauthor = \"A\"\nversion = \"1\"\nrig = \"rigs/alt.toml\"\nicon = \"icon.png\"\n",
                8,
            ),
            ("rigs/alt.toml", b"version = 2\n", 8),
            ("rig.toml", b"version = 1\n", 8),
        ]);
        let src = PackSource::from_zip_bytes(PathBuf::from("custom.zip"), zip_bytes).unwrap();
        let manifest = load_pack_manifest(&src).unwrap();
        assert_eq!(resolve_rig_rel(&src, Some(&manifest)), "rigs/alt.toml");
    }

    #[test]
    fn named_outfit_model_matching_and_theme_merge() {
        let mut rig = RigConfig {
            version: 2,
            canvas_width: 512.0,
            canvas_height: 512.0,
            hit_scale_ref: 1.0,
            bones: BonesConfig::default(),
            sit_bones: None,
            parts: Vec::new(),
            sit_parts: Vec::new(),
            expressions: HashMap::new(),
            poses: HashMap::new(),
            props: HashMap::new(),
            mesh_rig: None,
            ui: Some(UiAssetsConfig {
                theme: Some(UiThemeConfig {
                    hud_title: Some("#F8DEA0".into()),
                    hud_primary: Some("#F2F7FF".into()),
                    ..UiThemeConfig::default()
                }),
                ..UiAssetsConfig::default()
            }),
            outfits: vec![
                OutfitSpec {
                    id: "hydrogen".into(),
                    name: "氢猫".into(),
                    match_models: vec!["hydrogen".into()],
                    ui_theme: Some(UiThemeConfig {
                        hud_title: Some("#CBEFFF".into()),
                        ..UiThemeConfig::default()
                    }),
                    ..OutfitSpec::default()
                },
                OutfitSpec {
                    id: "neon".into(),
                    name: "氖猫".into(),
                    match_models: vec!["neon".into()],
                    ..OutfitSpec::default()
                },
            ],
        };
        assert!(rig.has_outfits());
        assert!(rig.has_named_outfits());
        assert_eq!(
            rig.match_outfit_for_model("Hydrogen", "gemini").map(|o| o.id.as_str()),
            Some("hydrogen")
        );
        assert_eq!(
            rig.match_outfit_for_model("Neon-Pro", "gemini").map(|o| o.id.as_str()),
            Some("neon")
        );
        assert!(rig.match_outfit_for_model("Gemini 2.5", "gemini").is_none());

        let merged = rig
            .resolved_ui_theme_for_outfit("hydrogen")
            .expect("merged theme");
        assert_eq!(merged.hud_title.as_deref(), Some("#CBEFFF"));
        assert_eq!(merged.hud_primary.as_deref(), Some("#F2F7FF"));
        rig.outfits.clear();
        assert!(!rig.has_named_outfits());
    }

    #[test]
    fn outfit_part_overrides_merge_cleanly() {
        let base_part = PartSpec {
            id: "prop_gemini_star".into(),
            texture: "parts/prop_gemini_star.png".into(),
            parent: BoneParent::Root,
            z_order: 100,
            anchor: [0.5, 0.5],
            offset: [-88.0, -14.0],
            scale: 0.135,
            scale_y: None,
            base_angle_deg: 5.0,
            spring: None,
            is_expression_plate: false,
            anim_role: Some("orbit_star".into()),
        };
        let sit_tail = PartSpec {
            id: "tail".into(),
            texture: "parts/tail.png".into(),
            parent: BoneParent::Torso,
            z_order: 10,
            anchor: [0.85, 0.55],
            offset: [-36.0, 40.0],
            scale: 0.36,
            scale_y: Some(0.34),
            base_angle_deg: -4.0,
            spring: None,
            is_expression_plate: false,
            anim_role: Some("tail".into()),
        };
        let mut overrides = HashMap::new();
        overrides.insert(
            "prop_gemini_star".into(),
            PartTransformOverride {
                scale: Some(0.172),
                anchor: Some([0.45, 0.55]),
                base_angle_deg: Some(-3.0),
                offset: Some([-92.0, -10.0]),
                ..PartTransformOverride::default()
            },
        );
        overrides.insert(
            "tail".into(),
            PartTransformOverride {
                offset_delta: Some([4.0, -2.5]),
                scale_y: Some(0.30),
                ..PartTransformOverride::default()
            },
        );
        let rig = RigConfig {
            version: 2,
            canvas_width: 512.0,
            canvas_height: 512.0,
            hit_scale_ref: 1.0,
            bones: BonesConfig::default(),
            sit_bones: None,
            parts: vec![base_part.clone()],
            sit_parts: vec![sit_tail.clone()],
            expressions: HashMap::new(),
            poses: HashMap::new(),
            props: HashMap::new(),
            mesh_rig: None,
            ui: None,
            outfits: vec![OutfitSpec {
                id: "helium".into(),
                name: "Helium".into(),
                part_overrides: overrides,
                ..OutfitSpec::default()
            }],
        };

        // Fallback when outfit is default
        let d = rig.resolved_part_transform(&base_part, "default");
        assert_eq!(d.anchor, [0.5, 0.5]);
        assert_eq!(d.offset, [-88.0, -14.0]);
        assert!((d.scale - 0.135).abs() < 1e-6);
        assert!((d.scale_y - 0.135).abs() < 1e-6);
        assert!((d.base_angle_deg - 5.0).abs() < 1e-6);

        // Full field override (scale also becomes scale_y when scale_y omitted)
        let p = rig.resolved_part_transform(&base_part, "helium");
        assert_eq!(p.anchor, [0.45, 0.55]);
        assert_eq!(p.offset, [-92.0, -10.0]);
        assert!((p.scale - 0.172).abs() < 1e-6);
        assert!((p.scale_y - 0.172).abs() < 1e-6);
        assert!((p.base_angle_deg - -3.0).abs() < 1e-6);

        // Additive offset_delta + scale_y override keeping base scale/anchor/angle
        let t = rig.resolved_part_transform(&sit_tail, "helium");
        assert_eq!(t.anchor, [0.85, 0.55]);
        assert_eq!(t.offset, [-32.0, 37.5]);
        assert!((t.scale - 0.36).abs() < 1e-6);
        assert!((t.scale_y - 0.30).abs() < 1e-6);
        assert!((t.base_angle_deg - -4.0).abs() < 1e-6);
    }
}
