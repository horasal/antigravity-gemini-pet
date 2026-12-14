use crate::config::AppConfig;
use crate::daemon::AppEvent;
use crate::i18n::{Lang, LangSetting, tray_strings, tray_tooltip};
use crate::pack_source::PackSource;
use crate::rig_schema::{PackManifest, discover_packs_in};
use std::path::PathBuf;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::event_loop::EventLoopProxy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ToggleVisible,
    ToggleAlwaysOnTop,
    ToggleRings,
    TogglePerch,
    ToggleFollowActive,
    ToggleAutonomousPlay,
    ResetCorner,
    ReloadDialogue,
    FocusAntigravity,
    ToggleSleep,
    RefreshQuota,
    TriggerHudEasterEgg,
    SwitchPack(String),
    SwitchLanguage(LangSetting),
    Quit,
}

pub struct TrayHandle {
    _tray: TrayIcon,
    pack_submenu: Submenu,
    lang_submenu: Submenu,
    pack_items: Vec<(PackManifest, MenuItem)>,
    pack_empty_item: Option<MenuItem>,
    lang_items: [(LangSetting, MenuItem); 3],
    item_vis: MenuItem,
    chk_top: CheckMenuItem,
    chk_rings: CheckMenuItem,
    chk_perch: CheckMenuItem,
    chk_follow: CheckMenuItem,
    chk_stay_put: CheckMenuItem,
    item_corner: MenuItem,
    item_focus: MenuItem,
    item_sleep: MenuItem,
    item_quota: MenuItem,
    item_easter: MenuItem,
    item_reload: MenuItem,
    item_quit: MenuItem,
}

impl TrayHandle {
    pub fn update_pack_identity(
        &self,
        pack: &PackSource,
        pack_icon_rel: &str,
        active_pack_id: &str,
        display_name: &str,
        lang: Lang,
    ) {
        if let Ok(icon) = load_tray_icon(pack, pack_icon_rel) {
            let _ = self._tray.set_icon(Some(icon));
        }
        let _ = self._tray.set_tooltip(Some(tray_tooltip(display_name, lang)));
        for (manifest, item) in &self.pack_items {
            let pname = manifest.display_name(lang);
            let label = if manifest.id == active_pack_id {
                format!("✓ {pname}")
            } else {
                pname.to_string()
            };
            item.set_text(label);
        }
    }

    pub fn sync_config_checks(&self, config: &AppConfig) {
        self.chk_top.set_checked(config.always_on_top);
        self.chk_rings.set_checked(config.show_rings);
        self.chk_perch.set_checked(config.enable_window_perch);
        self.chk_follow.set_checked(config.follow_active_window);
        self.chk_stay_put.set_checked(!config.autonomous_idle_play);
    }

    pub fn apply_language(
        &self,
        lang: Lang,
        setting: LangSetting,
        active_pack_id: &str,
        active_display_name: &str,
    ) {
        let s = tray_strings(lang);
        let _ = self._tray.set_tooltip(Some(tray_tooltip(active_display_name, lang)));
        self.pack_submenu.set_text(s.pack_submenu);
        self.lang_submenu.set_text(s.lang_submenu);
        if let Some(empty) = &self.pack_empty_item {
            empty.set_text(s.default_pack);
        }
        for (manifest, item) in &self.pack_items {
            let pname = manifest.display_name(lang);
            let label = if manifest.id == active_pack_id {
                format!("✓ {pname}")
            } else {
                pname.to_string()
            };
            item.set_text(label);
        }
        for (opt, item) in &self.lang_items {
            let base = match opt {
                LangSetting::Auto => s.lang_auto,
                LangSetting::Zh => s.lang_zh,
                LangSetting::En => s.lang_en,
            };
            let label = if *opt == setting {
                format!("✓ {base}")
            } else {
                base.to_string()
            };
            item.set_text(label);
        }
        self.item_vis.set_text(s.visible);
        self.chk_top.set_text(s.always_on_top);
        self.chk_rings.set_text(s.show_rings);
        self.chk_perch.set_text(s.perch);
        self.chk_follow.set_text(s.follow_active);
        self.chk_stay_put.set_text(s.stay_put);
        self.item_corner.set_text(s.reset_corner);
        self.item_focus.set_text(s.focus_agy);
        self.item_sleep.set_text(s.sleep_wake);
        self.item_quota.set_text(s.refresh_quota);
        self.item_easter.set_text(s.hud_easter);
        self.item_reload.set_text(s.reload_dialogue);
        self.item_quit.set_text(s.quit);
    }
}

pub fn init_tray(
    pack: &PackSource,
    pack_icon_rel: &str,
    pack_display_name: &str,
    search_dirs: &[PathBuf],
    config: &AppConfig,
    lang: Lang,
    proxy: EventLoopProxy<AppEvent>,
) -> Result<TrayHandle, String> {
    let icon = load_tray_icon(pack, pack_icon_rel)?;
    let s = tray_strings(lang);

    let id_vis = MenuId::new("toggle_visible");
    let id_top = MenuId::new("toggle_always_on_top");
    let id_rings = MenuId::new("toggle_rings");
    let id_perch = MenuId::new("toggle_perch");
    let id_follow = MenuId::new("toggle_follow");
    let id_auto_play = MenuId::new("toggle_autonomous_play");
    let id_corner = MenuId::new("reset_corner");
    let id_reload = MenuId::new("reload_dialogue");
    let id_focus = MenuId::new("focus_agy");
    let id_sleep = MenuId::new("toggle_sleep");
    let id_quota = MenuId::new("refresh_quota");
    let id_easter = MenuId::new("trigger_hud_easter_egg");
    let id_lang_auto = MenuId::new("lang:auto");
    let id_lang_zh = MenuId::new("lang:zh");
    let id_lang_en = MenuId::new("lang:en");
    let id_quit = MenuId::new("quit");

    let packs = discover_packs_in(search_dirs);
    let pack_submenu = Submenu::new(s.pack_submenu, true);
    let mut pack_ids: Vec<(MenuId, String)> = Vec::new();
    let mut pack_items: Vec<(PackManifest, MenuItem)> = Vec::new();
    let mut pack_empty_item: Option<MenuItem> = None;
    if packs.is_empty() {
        let empty = MenuItem::new(s.default_pack, false, None);
        let _ = pack_submenu.append(&empty);
        pack_empty_item = Some(empty);
    } else {
        for pack in packs {
            let Ok(src) = PackSource::open(&pack.dir) else {
                continue;
            };
            if !src.exists(&pack.manifest.rig) {
                continue;
            }
            let pid = pack.manifest.id.clone();
            let pname = pack.manifest.display_name(lang).to_string();
            tracing::debug!(
                "Registered tray pack '{}' (zip={}, path={})",
                pid,
                pack.is_zip,
                pack.dir.display()
            );
            let menu_id = MenuId::new(format!("pack:{pid}"));
            let label = if pid == config.active_pack {
                format!("✓ {pname}")
            } else {
                pname
            };
            let item = MenuItem::with_id(menu_id.clone(), label, true, None);
            let _ = pack_submenu.append(&item);
            pack_ids.push((menu_id, pid));
            pack_items.push((pack.manifest, item));
        }
    }

    let lang_submenu = Submenu::new(s.lang_submenu, true);
    let lang_label = |setting: LangSetting, base: &str| {
        if config.language == setting {
            format!("✓ {base}")
        } else {
            base.to_string()
        }
    };
    let mi_lang_auto = MenuItem::with_id(
        id_lang_auto.clone(),
        lang_label(LangSetting::Auto, s.lang_auto),
        true,
        None,
    );
    let mi_lang_zh = MenuItem::with_id(
        id_lang_zh.clone(),
        lang_label(LangSetting::Zh, s.lang_zh),
        true,
        None,
    );
    let mi_lang_en = MenuItem::with_id(
        id_lang_en.clone(),
        lang_label(LangSetting::En, s.lang_en),
        true,
        None,
    );
    let _ = lang_submenu.append(&mi_lang_auto);
    let _ = lang_submenu.append(&mi_lang_zh);
    let _ = lang_submenu.append(&mi_lang_en);
    let lang_items = [
        (LangSetting::Auto, mi_lang_auto),
        (LangSetting::Zh, mi_lang_zh),
        (LangSetting::En, mi_lang_en),
    ];

    let item_vis = MenuItem::with_id(id_vis.clone(), s.visible, true, None);
    let chk_top = CheckMenuItem::with_id(
        id_top.clone(),
        s.always_on_top,
        true,
        config.always_on_top,
        None,
    );
    let chk_rings = CheckMenuItem::with_id(
        id_rings.clone(),
        s.show_rings,
        true,
        config.show_rings,
        None,
    );
    let chk_perch = CheckMenuItem::with_id(
        id_perch.clone(),
        s.perch,
        true,
        config.enable_window_perch,
        None,
    );
    let chk_follow = CheckMenuItem::with_id(
        id_follow.clone(),
        s.follow_active,
        true,
        config.follow_active_window,
        None,
    );
    let chk_stay_put = CheckMenuItem::with_id(
        id_auto_play.clone(),
        s.stay_put,
        true,
        !config.autonomous_idle_play,
        None,
    );
    let item_corner = MenuItem::with_id(id_corner.clone(), s.reset_corner, true, None);
    let item_focus = MenuItem::with_id(id_focus.clone(), s.focus_agy, true, None);
    let item_sleep = MenuItem::with_id(id_sleep.clone(), s.sleep_wake, true, None);
    let item_quota = MenuItem::with_id(id_quota.clone(), s.refresh_quota, true, None);
    let item_easter = MenuItem::with_id(id_easter.clone(), s.hud_easter, true, None);
    let item_reload = MenuItem::with_id(id_reload.clone(), s.reload_dialogue, true, None);
    let item_quit = MenuItem::with_id(id_quit.clone(), s.quit, true, None);

    let menu = Menu::new();
    let _ = menu.append(&item_vis);
    let _ = menu.append(&chk_top);
    let _ = menu.append(&chk_rings);
    let _ = menu.append(&chk_perch);
    let _ = menu.append(&chk_follow);
    let _ = menu.append(&chk_stay_put);
    let _ = menu.append(&item_corner);
    let _ = menu.append(&pack_submenu);
    let _ = menu.append(&lang_submenu);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_focus);
    let _ = menu.append(&item_sleep);
    let _ = menu.append(&item_quota);
    let _ = menu.append(&item_easter);
    let _ = menu.append(&item_reload);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_quit);

    let proxy_tray = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click { .. } = ev {
            let _ = proxy_tray.send_event(AppEvent::TrayClick);
        }
    }));

    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        let action = if ev.id == id_vis {
            Some(TrayAction::ToggleVisible)
        } else if ev.id == id_top {
            Some(TrayAction::ToggleAlwaysOnTop)
        } else if ev.id == id_rings {
            Some(TrayAction::ToggleRings)
        } else if ev.id == id_perch {
            Some(TrayAction::TogglePerch)
        } else if ev.id == id_follow {
            Some(TrayAction::ToggleFollowActive)
        } else if ev.id == id_auto_play {
            Some(TrayAction::ToggleAutonomousPlay)
        } else if ev.id == id_corner {
            Some(TrayAction::ResetCorner)
        } else if ev.id == id_reload {
            Some(TrayAction::ReloadDialogue)
        } else if ev.id == id_focus {
            Some(TrayAction::FocusAntigravity)
        } else if ev.id == id_sleep {
            Some(TrayAction::ToggleSleep)
        } else if ev.id == id_quota {
            Some(TrayAction::RefreshQuota)
        } else if ev.id == id_easter {
            Some(TrayAction::TriggerHudEasterEgg)
        } else if ev.id == id_lang_auto {
            Some(TrayAction::SwitchLanguage(LangSetting::Auto))
        } else if ev.id == id_lang_zh {
            Some(TrayAction::SwitchLanguage(LangSetting::Zh))
        } else if ev.id == id_lang_en {
            Some(TrayAction::SwitchLanguage(LangSetting::En))
        } else if ev.id == id_quit {
            Some(TrayAction::Quit)
        } else {
            pack_ids
                .iter()
                .find(|(id, _)| *id == ev.id)
                .map(|(_, pack_id)| TrayAction::SwitchPack(pack_id.clone()))
        };
        if let Some(a) = action {
            let _ = proxy.send_event(AppEvent::TrayMenu(a));
        }
    }));

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(tray_tooltip(pack_display_name, lang))
        .with_icon(icon)
        .build()
        .map_err(|e| format!("build tray icon: {e}"))?;

    Ok(TrayHandle {
        _tray: tray,
        pack_submenu,
        lang_submenu,
        pack_items,
        pack_empty_item,
        lang_items,
        item_vis,
        chk_top,
        chk_rings,
        chk_perch,
        chk_follow,
        chk_stay_put,
        item_corner,
        item_focus,
        item_sleep,
        item_quota,
        item_easter,
        item_reload,
        item_quit,
    })
}

fn load_tray_icon(pack: &PackSource, pack_icon_rel: &str) -> Result<Icon, String> {
    let mut icon_imgs = Vec::new();
    if let Ok(img) = pack.load_rgba_image(pack_icon_rel) {
        icon_imgs.push(img);
    } else if pack_icon_rel != "icon.png" {
        if let Ok(img) = pack.load_rgba_image("icon.png") {
            icon_imgs.push(img);
        }
    }

    if let Some(img) = icon_imgs.into_iter().next() {
        let resized = image::DynamicImage::ImageRgba8(img)
            .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let (w, h) = resized.dimensions();
        return Icon::from_rgba(resized.into_raw(), w, h)
            .map_err(|e| format!("Icon::from_rgba: {e}"));
    }

    // Fallback 16x16 periwinkle dot
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = 123;
        px[1] = 140;
        px[2] = 255;
        px[3] = 255;
    }
    Icon::from_rgba(rgba, 16, 16).map_err(|e| format!("fallback tray icon: {e}"))
}
