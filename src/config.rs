use crate::i18n::{Lang, LangSetting};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub language: LangSetting,
    pub show_rings: bool,
    pub always_on_top: bool,
    pub enable_window_perch: bool,
    pub follow_active_window: bool,
    pub autonomous_idle_play: bool,
    pub pet_scale: f32,
    pub mute_bubbles: bool,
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
            show_rings: true,
            always_on_top: true,
            enable_window_perch: true,
            follow_active_window: false,
            autonomous_idle_play: true,
            pet_scale: 1.0,
            mute_bubbles: false,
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

    pub fn load_or_default() -> Self {
        let path = Self::config_path();
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;
        fs::write(&path, body).map_err(|e| format!("write config: {e}"))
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
            if zip_cand.is_file() {
                return Some(zip_cand);
            }
            let dir_cand = dir.join(&self.active_pack);
            if dir_cand.is_dir() {
                return Some(dir_cand);
            }
        }
        discovered
            .iter()
            .find(|p| p.manifest.id == "gemini-chibi")
            .or_else(|| discovered.first())
            .map(|p| p.dir.clone())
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
}
