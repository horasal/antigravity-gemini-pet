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
    pub is_zip: bool,
}

pub fn load_pack_manifest(source: &PackSource) -> Result<PackManifest, String> {
    let raw = source.read_to_string("pack.toml")?;
    toml::from_str::<PackManifest>(&raw)
        .map_err(|e| format!("parse pack.toml in {}: {e}", source.path().display()))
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
    fn pack_manifest_roundtrip_and_discovery_work() {
        let dir = std::env::temp_dir().join(format!("gemini_chan_packs_{}", std::process::id()));
        let pack_dir = dir.join("demo-pack");
        let _ = fs::create_dir_all(&pack_dir);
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
        fs::write(pack_dir.join("pack.toml"), toml::to_string_pretty(&manifest).unwrap()).unwrap();
        let found = discover_packs(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].manifest.id, "demo-pack");
        assert!(!found[0].is_zip);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_packs_finds_zip_and_deduplicates_against_dir() {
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
    fn bundled_wuning_silver_palace_zip_loads_rig_theme_and_dialogue() {
        let zip_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs")
            .join("wuning-silver-palace.zip");
        assert!(
            zip_path.is_file(),
            "expected packaged archive at {}",
            zip_path.display()
        );

        let src = PackSource::open(&zip_path).expect("wuning zip must open");
        let manifest = load_pack_manifest(&src).expect("manifest must load");
        assert_eq!(manifest.id, "wuning-silver-palace");
        assert_eq!(manifest.name, "雾宁（白银之城）");
        assert_eq!(manifest.display_name(Lang::En), "Wuning (Silver Palace)");
        assert_eq!(manifest.dialogue_for(Lang::En), Some("dialogue/en_wuning.toml"));

        let assets = crate::puppet::PuppetAssets::load_from_source(&src)
            .expect("PuppetAssets must load cleanly from wuning zip");
        assert_eq!(assets.rig.expressions.len(), 12);
        let mut ref_dims: Option<(u32, u32)> = None;
        let mut min_chin = u32::MAX;
        let mut max_chin = 0u32;
        for (expr_name, tex_rel) in &assets.rig.expressions {
            let tex = assets
                .textures
                .get(tex_rel)
                .unwrap_or_else(|| panic!("missing texture for expression '{expr_name}'"));
            if let Some((rw, rh)) = ref_dims {
                assert_eq!(
                    (tex.width, tex.height),
                    (rw, rh),
                    "expression '{expr_name}' dimensions mismatch"
                );
            } else {
                ref_dims = Some((tex.width, tex.height));
            }
            let cx = tex.width / 2;
            let mut chin_y = 0u32;
            for y in 0..tex.height {
                let idx = ((y * tex.width + cx) * 4 + 3) as usize;
                if tex.rgba[idx] > 40 {
                    chin_y = y;
                }
            }
            assert!(chin_y > tex.height / 2, "invalid chin_y for '{expr_name}': {chin_y}");
            min_chin = min_chin.min(chin_y);
            max_chin = max_chin.max(chin_y);
        }
        assert!(
            max_chin - min_chin <= 3,
            "all 12 wuning expressions must share a uniform chin baseline (min={min_chin}, max={max_chin})"
        );
        for key in ["wrench", "quill_pad", "magnifier", "teacup"] {
            assert!(
                assets.rig.props.contains_key(key),
                "missing prop '{key}' in wuning rig"
            );
        }
        assert!(
            assets.rig.sit_parts.iter().any(|p| p.id == "sit_body_crossed"),
            "sit_parts must contain sit_body_crossed"
        );
        assert!(
            assets.rig.sit_parts.iter().all(|p| p.id != "cloak_back"),
            "sit_parts must exclude standing cloak_back"
        );
        assert!(
            assets.rig.ui.as_ref().and_then(|u| u.theme.as_ref()).is_some(),
            "wuning UI theme must be configured"
        );

        let dlg_fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("zh_cn_wuning.toml");
        let engine = crate::dialogue::DialogueEngine::load_from_pack(
            &src,
            manifest.dialogue.as_deref(),
            None,
            &dlg_fallback,
        )
        .expect("DialogueEngine must load dialogue from wuning zip");
        drop(engine);
    }

    #[test]
    fn bundled_gemini_chibi_zip_loads_i18n_manifests_and_dialogue() {
        let zip_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs")
            .join("gemini-chibi.zip");
        assert!(zip_path.is_file(), "expected {}", zip_path.display());
        let src = PackSource::open(&zip_path).expect("gemini-chibi zip must open");
        let manifest = load_pack_manifest(&src).expect("manifest must load");
        assert_eq!(manifest.id, "gemini-chibi");
        assert_eq!(manifest.display_name(Lang::Zh), "哈基米");
        assert_eq!(manifest.display_name(Lang::En), "gemini-chan (Hakimi)");
        assert_eq!(manifest.dialogue_for(Lang::Zh), Some("dialogue/zh_cn_hakimi.toml"));
        assert_eq!(manifest.dialogue_for(Lang::En), Some("dialogue/en_hakimi.toml"));

        let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("dialogue")
            .join("en_hakimi.toml");
        let mut engine = crate::dialogue::DialogueEngine::load_from_pack_for_lang(
            &src,
            manifest.dialogue_for(Lang::En),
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
        };
        assert!(synthetic_winter.has_winter_outfit());

        let local_mesh_zip = packs_dir.join("hagemi-mesh.zip");
        if local_mesh_zip.is_file() {
            let src = PackSource::open(&local_mesh_zip).expect("open optional local mesh zip");
            let raw = src.read_to_string("rig.toml").expect("read rig.toml");
            let rig: RigConfig = toml::from_str(&raw).expect("parse rig.toml");
            assert!(rig.has_winter_outfit());
        }
    }
}
