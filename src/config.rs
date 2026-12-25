use crate::i18n::{Lang, LangSetting};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HudDisplayMode {
    #[default]
    Always,
    Hover,
    Hidden,
}

impl HudDisplayMode {
    pub fn next(self) -> Self {
        match self {
            Self::Always => Self::Hover,
            Self::Hover => Self::Hidden,
            Self::Hidden => Self::Always,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OutfitSetting {
    #[default]
    Auto,
    Default,
    Winter,
    Named(String),
}

impl OutfitSetting {
    pub fn from_str_id(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "" | "auto" => Self::Auto,
            "default" => Self::Default,
            "winter" => Self::Winter,
            _ => Self::Named(norm),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Default => "default",
            Self::Winter => "winter",
            Self::Named(id) => id.as_str(),
        }
    }
}

impl Serialize for OutfitSetting {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for OutfitSetting {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from_str_id(&s))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub language: LangSetting,
    /// Legacy global outfit field kept for backwards-compatible deserialization and preserved until migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outfit: Option<OutfitSetting>,
    /// Per-pack outfit preference (only used by packs declaring outfit variants).
    #[serde(default)]
    pub pack_outfits: HashMap<String, OutfitSetting>,
    pub show_rings: bool,
    #[serde(default)]
    pub hud_mode: Option<HudDisplayMode>,
    pub always_on_top: bool,
    pub enable_window_perch: bool,
    pub follow_active_window: bool,
    pub autonomous_idle_play: bool,
    pub pet_scale: f32,
    pub mute_bubbles: bool,
    #[serde(default)]
    pub privacy_mode: bool,
    pub autostart_daemon_on_hook: bool,
    pub active_pack: String,
    pub dialogue_path: Option<PathBuf>,
    pub assets_dir: Option<PathBuf>,
    pub agy_bin: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: LangSetting::Auto,
            outfit: None,
            pack_outfits: HashMap::new(),
            show_rings: true,
            hud_mode: Some(HudDisplayMode::Always),
            always_on_top: true,
            enable_window_perch: true,
            follow_active_window: false,
            autonomous_idle_play: true,
            pet_scale: 1.0,
            mute_bubbles: false,
            privacy_mode: false,
            autostart_daemon_on_hook: false,
            active_pack: "gemini-chibi".into(),
            dialogue_path: None,
            assets_dir: None,
            agy_bin: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("gemini-chan").join("config.toml")
    }

    fn backup_unreadable_config(path: &Path) -> Result<PathBuf, String> {
        let mut bak = path.with_extension("toml.bak");
        if bak.exists() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            bak = path.with_extension(format!("toml.{stamp}.bak"));
            let mut idx = 1u32;
            while bak.exists() && idx < 100 {
                bak = path.with_extension(format!("toml.{stamp}.{idx}.bak"));
                idx += 1;
            }
        }
        fs::copy(path, &bak).map_err(|e| format!("backup {} -> {}: {e}", path.display(), bak.display()))?;
        Ok(bak)
    }

    pub fn load_checked_from(path: &Path) -> (Self, Option<String>) {
        match fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Self>(&text) {
                Ok(cfg) => (cfg, None),
                Err(err) => {
                    let mut msg = format!("parse config {}: {err}", path.display());
                    match Self::backup_unreadable_config(path) {
                        Ok(bak) => {
                            tracing::warn!("{msg}; backed up to {} and using defaults", bak.display());
                        }
                        Err(be) => {
                            tracing::warn!("{msg}; {be}");
                            msg.push_str(&format!(" ({be})"));
                        }
                    }
                    (Self::default(), Some(msg))
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(err) => {
                let mut msg = format!("read config {}: {err}", path.display());
                if path.is_file() {
                    match Self::backup_unreadable_config(path) {
                        Ok(bak) => {
                            tracing::warn!("{msg}; backed up to {} and using defaults", bak.display());
                        }
                        Err(be) => {
                            tracing::warn!("{msg}; {be}");
                            msg.push_str(&format!(" ({be})"));
                        }
                    }
                } else {
                    tracing::warn!("{msg}; using defaults");
                }
                (Self::default(), Some(msg))
            }
        }
    }

    pub fn load_checked() -> (Self, Option<String>) {
        Self::load_checked_from(&Self::config_path())
    }

    pub fn load_or_default() -> Self {
        Self::load_checked().0
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;
        let mut tmp_os = path.as_os_str().to_os_string();
        tmp_os.push(".tmp");
        let tmp_path = PathBuf::from(tmp_os);
        if let Err(e) = fs::write(&tmp_path, body) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("write temp config {}: {e}", tmp_path.display()));
        }
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("finalize config {}: {e}", path.display()));
        }
        Ok(())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::config_path())
    }

    pub fn resolve_packs_dir(&self) -> PathBuf {
        resolve_resource_path(Path::new("assets/packs"))
    }

    pub fn pack_search_dirs(&self) -> Vec<PathBuf> {
        let mut raw = vec![self.resolve_packs_dir()];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                raw.push(dir.join("packs"));
                raw.push(dir.to_path_buf());
            }
        }
        if let Some(data_dir) = dirs::data_dir() {
            raw.push(data_dir.join("gemini-chan").join("packs"));
        }
        raw.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join("packs"));

        let mut deduped: Vec<PathBuf> = Vec::new();
        for cand in raw {
            let norm = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
            if !deduped
                .iter()
                .any(|existing| fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == norm)
            {
                deduped.push(cand);
            }
        }
        deduped
    }

    pub fn resolve_pack_dir(&self) -> PathBuf {
        let search_dirs = self.pack_search_dirs();
        if let Some(found) = self.resolve_pack_in_dirs(&search_dirs) {
            return found;
        }
        self.resolve_packs_dir().join(&self.active_pack)
    }

    pub(crate) fn resolve_pack_in_dirs(&self, search_dirs: &[PathBuf]) -> Option<PathBuf> {
        if let Some(p) = &self.assets_dir {
            if p.exists() {
                return Some(p.clone());
            }
        }
        let discovered = crate::rig_schema::discover_packs_in(search_dirs);
        if let Some(entry) = discovered.iter().find(|p| p.manifest.id == self.active_pack) {
            return Some(entry.dir.clone());
        }
        for dir in search_dirs {
            let zip_cand = dir.join(format!("{}.zip", self.active_pack));
            if zip_cand.is_file() && crate::pack_source::PackSource::open(&zip_cand).is_ok() {
                return Some(zip_cand);
            }
            let dir_cand = dir.join(&self.active_pack);
            if dir_cand.is_dir() && crate::pack_source::PackSource::open(&dir_cand).is_ok() {
                return Some(dir_cand);
            }
        }
        discovered
            .iter()
            .find(|p| p.manifest.id == "gemini-chibi")
            .or_else(|| discovered.first())
            .map(|p| p.dir.clone())
    }

    pub fn outfit_for_pack(&self, pack_id: &str) -> OutfitSetting {
        self.pack_outfits
            .get(pack_id)
            .cloned()
            .or_else(|| self.outfit.clone())
            .unwrap_or(OutfitSetting::Auto)
    }

    pub fn set_outfit_for_pack(&mut self, pack_id: &str, outfit: OutfitSetting) {
        self.pack_outfits.insert(pack_id.to_string(), outfit);
        self.outfit = None;
    }

    pub fn resolved_hud_mode(&self) -> HudDisplayMode {
        self.hud_mode.unwrap_or(if self.show_rings {
            HudDisplayMode::Always
        } else {
            HudDisplayMode::Hidden
        })
    }

    pub fn set_hud_mode(&mut self, mode: HudDisplayMode) {
        self.hud_mode = Some(mode);
        self.show_rings = mode != HudDisplayMode::Hidden;
    }

    pub fn resolved_lang(&self) -> Lang {
        self.language.resolve()
    }

    pub fn resolve_fonts_dir(&self) -> PathBuf {
        resolve_resource_path(Path::new("assets/fonts"))
    }

    pub fn resolve_default_dialogue_path_for(&self, lang: Lang) -> PathBuf {
        match lang {
            Lang::Zh => resolve_resource_path(Path::new("assets/dialogue/zh_cn_hakimi.toml")),
            Lang::En => {
                let en = resolve_resource_path(Path::new("assets/dialogue/en_hakimi.toml"));
                if en.exists() {
                    en
                } else {
                    resolve_resource_path(Path::new("assets/dialogue/zh_cn_hakimi.toml"))
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn resolve_default_dialogue_path(&self) -> PathBuf {
        self.resolve_default_dialogue_path_for(self.resolved_lang())
    }
}

pub fn resolve_resource_path(rel: &Path) -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(rel));
            if let Some(p1) = dir.parent() {
                candidates.push(p1.join(rel));
                if let Some(p2) = p1.parent() {
                    candidates.push(p2.join(rel));
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(rel));
    }
    if let Some(data_dir) = dirs::data_dir() {
        candidates.push(data_dir.join("gemini-chan").join(rel));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel));

    for cand in candidates {
        if cand.exists() {
            return cand;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig_schema::PackManifest;
    use std::collections::HashMap;

    #[test]
    fn resolve_pack_falls_back_cleanly_when_active_pack_is_deleted() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_cfg_fallback_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let fallback_dir = dir.join("backup-pack");
        fs::create_dir_all(&fallback_dir).unwrap();
        let manifest = PackManifest {
            id: "backup-pack".into(),
            name: "Backup".into(),
            version: "0.1.0".into(),
            author: "tester".into(),
            rig: "rig.toml".into(),
            icon: "icon.png".into(),
            dialogue: None,
            name_i18n: HashMap::new(),
            dialogue_i18n: HashMap::new(),
        };
        fs::write(
            fallback_dir.join("pack.toml"),
            toml::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let cfg = AppConfig {
            active_pack: "deleted-missing-pack".into(),
            ..AppConfig::default()
        };
        let resolved = cfg
            .resolve_pack_in_dirs(std::slice::from_ref(&dir))
            .expect("should fall back to available pack");
        assert_eq!(resolved, fallback_dir);

        // Also check full resolve_pack_dir() recovers to gemini-chibi when active_pack is missing
        let prod = cfg.resolve_pack_dir();
        assert!(prod.exists(), "fallback pack path should exist: {}", prod.display());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_pack_outfit_settings_and_legacy_fallback() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.outfit_for_pack("winter-sample-pack"), OutfitSetting::Auto);
        assert_eq!(cfg.outfit_for_pack("gemini-chibi"), OutfitSetting::Auto);

        let legacy: AppConfig = toml::from_str(r#"outfit = "winter""#).unwrap();
        assert_eq!(legacy.outfit_for_pack("winter-sample-pack"), OutfitSetting::Winter);

        cfg.set_outfit_for_pack("winter-sample-pack", OutfitSetting::Winter);
        assert_eq!(cfg.outfit_for_pack("winter-sample-pack"), OutfitSetting::Winter);
        assert_eq!(cfg.outfit_for_pack("gemini-chibi"), OutfitSetting::Auto);
        assert!(cfg.outfit.is_none());

        let saved = toml::to_string_pretty(&cfg).unwrap();
        assert!(!saved.contains("\noutfit ="));
        let reloaded: AppConfig = toml::from_str(&saved).unwrap();
        assert_eq!(reloaded.outfit_for_pack("winter-sample-pack"), OutfitSetting::Winter);
        assert_eq!(reloaded.outfit_for_pack("gemini-chibi"), OutfitSetting::Auto);

        cfg.set_outfit_for_pack("gemini-chibi", OutfitSetting::Named("neon".into()));
        let saved_named = toml::to_string_pretty(&cfg).unwrap();
        assert!(saved_named.contains("neon"));
        let reloaded_named: AppConfig = toml::from_str(&saved_named).unwrap();
        assert_eq!(
            reloaded_named.outfit_for_pack("gemini-chibi"),
            OutfitSetting::Named("neon".into())
        );
    }

    #[test]
    fn hud_mode_legacy_fallback_and_roundtrip() {
        let legacy_off: AppConfig = toml::from_str("show_rings = false").unwrap();
        assert_eq!(legacy_off.resolved_hud_mode(), HudDisplayMode::Hidden);

        let legacy_on: AppConfig = toml::from_str("show_rings = true").unwrap();
        assert_eq!(legacy_on.resolved_hud_mode(), HudDisplayMode::Always);

        let explicit_hover: AppConfig = toml::from_str(r#"hud_mode = "hover""#).unwrap();
        assert_eq!(explicit_hover.resolved_hud_mode(), HudDisplayMode::Hover);

        assert_eq!(HudDisplayMode::Always.next(), HudDisplayMode::Hover);
        assert_eq!(HudDisplayMode::Hover.next(), HudDisplayMode::Hidden);
        assert_eq!(HudDisplayMode::Hidden.next(), HudDisplayMode::Always);

        let mut cfg = AppConfig::default();
        cfg.set_hud_mode(HudDisplayMode::Hover);
        assert_eq!(cfg.resolved_hud_mode(), HudDisplayMode::Hover);
        assert!(cfg.show_rings);
        let saved = toml::to_string_pretty(&cfg).unwrap();
        let reloaded: AppConfig = toml::from_str(&saved).unwrap();
        assert_eq!(reloaded.resolved_hud_mode(), HudDisplayMode::Hover);
    }

    #[test]
    fn corrupt_config_backs_up_and_warns_while_legacy_outfit_persists() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_cfg_corrupt_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.toml");
        fs::write(&cfg_path, "not valid = [ toml").unwrap();

        let (cfg, warn) = AppConfig::load_checked_from(&cfg_path);
        assert!(warn.is_some(), "corrupt TOML must return warning");
        assert_eq!(cfg.active_pack, AppConfig::default().active_pack);
        assert!(dir.join("config.toml.bak").is_file(), "must back up corrupt config");

        // Second corrupt config when config.toml.bak already exists must create a distinct timestamped backup
        fs::write(&cfg_path, [0xFFu8, 0xFEu8, 0x00u8]).unwrap();
        let (_, warn2) = AppConfig::load_checked_from(&cfg_path);
        assert!(warn2.is_some(), "non-UTF-8 config must return warning");
        let bak_count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
            .count();
        assert!(bak_count >= 2, "must preserve existing .bak and create a new backup for non-UTF-8 file");

        let legacy: AppConfig = toml::from_str("outfit = \"winter\"\n").unwrap();
        let saved_path = dir.join("legacy.toml");
        legacy.save_to(&saved_path).unwrap();
        let reloaded = AppConfig::load_checked_from(&saved_path).0;
        assert_eq!(reloaded.outfit, Some(OutfitSetting::Winter));

        // Corrupt ZIP in search dir must be skipped by resolve_pack_in_dirs
        let pack_dir = dir.join("packs");
        fs::create_dir_all(&pack_dir).unwrap();
        fs::write(pack_dir.join("bad-pack.zip"), b"not a real zip").unwrap();
        let bad_cfg = AppConfig {
            active_pack: "bad-pack".into(),
            ..AppConfig::default()
        };
        assert!(bad_cfg.resolve_pack_in_dirs(std::slice::from_ref(&pack_dir)).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
