use crate::config::{AppConfig, HudDisplayMode, OutfitSetting};
use crate::daemon::AppEvent;
use crate::i18n::{Lang, LangSetting, tray_strings, tray_tooltip};
use crate::pack_source::PackSource;
use crate::rig_schema::{PackManifest, RigConfig, discover_packs_in, resolve_rig_rel};
use std::path::PathBuf;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::event_loop::EventLoopProxy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ToggleVisible,
    ToggleAlwaysOnTop,
    SetHudMode(HudDisplayMode),
    ToggleMuteBubbles,
    TogglePrivacyMode,
    ToggleClickThrough,
    TogglePerch,
    ToggleFollowActive,
    ToggleAutonomousPlay,
    ResetCorner,
    RescanPacks,
    ReloadDialogue,
    FocusAntigravity,
    ToggleSleep,
    RefreshQuota,
    SwitchPack(String),
    SwitchPackOutfit(String, OutfitSetting),
    SwitchLanguage(LangSetting),
    Quit,
}

enum OutfitMenuLabel {
    SeasonalAuto,
    SeasonalDefault,
    SeasonalWinter,
    ModelAuto,
    OriginalDefault,
    Named(crate::rig_schema::OutfitSpec),
}

impl OutfitMenuLabel {
    fn text(&self, lang: Lang) -> String {
        let s = tray_strings(lang);
        match self {
            Self::SeasonalAuto => s.outfit_auto.to_string(),
            Self::SeasonalDefault => s.outfit_default.to_string(),
            Self::SeasonalWinter => s.outfit_winter.to_string(),
            Self::ModelAuto => s.outfit_auto_model.to_string(),
            Self::OriginalDefault => s.outfit_original.to_string(),
            Self::Named(spec) => spec.display_name(lang).to_string(),
        }
    }
}

enum PackMenuEntry {
    Simple {
        manifest: PackManifest,
        item: MenuItem,
    },
    WithOutfits {
        manifest: PackManifest,
        submenu: Submenu,
        activate_item: MenuItem,
        outfit_items: Vec<(OutfitSetting, OutfitMenuLabel, MenuItem)>,
    },
}

pub struct TrayHandle {
    _tray: TrayIcon,
    pack_submenu: Submenu,
    settings_submenu: Submenu,
    hud_submenu: Submenu,
    lang_submenu: Submenu,
    pack_entries: Vec<PackMenuEntry>,
    pack_empty_item: Option<MenuItem>,
    hud_items: [(HudDisplayMode, MenuItem); 3],
    lang_items: [(LangSetting, MenuItem); 3],
    item_vis: MenuItem,
    chk_top: CheckMenuItem,
    chk_mute_bubbles: CheckMenuItem,
    chk_privacy: CheckMenuItem,
    chk_click_through: CheckMenuItem,
    chk_perch: CheckMenuItem,
    chk_follow: CheckMenuItem,
    chk_stay_put: CheckMenuItem,
    item_corner: MenuItem,
    item_rescan_packs: MenuItem,
    item_focus: MenuItem,
    item_sleep: MenuItem,
    item_quota: MenuItem,
    item_reload: MenuItem,
    item_quit: MenuItem,
}

impl TrayHandle {
    pub fn update_pack_identity(
        &self,
        pack: &PackSource,
        pack_icon_rel: &str,
        config: &AppConfig,
        display_name: &str,
        lang: Lang,
    ) {
        if let Ok(icon) = load_tray_icon(pack, pack_icon_rel) {
            let _ = self._tray.set_icon(Some(icon));
        }
        let _ = self._tray.set_tooltip(Some(tray_tooltip(display_name, lang)));
        self.sync_pack_menu(config, lang);
    }

    pub fn sync_config_checks(&self, config: &AppConfig, click_through: bool, lang: Lang) {
        self.chk_top.set_checked(config.always_on_top);
        self.sync_hud_menu(config, lang);
        self.chk_mute_bubbles.set_checked(config.mute_bubbles);
        self.chk_privacy.set_checked(config.privacy_mode);
        self.chk_click_through.set_checked(click_through);
        self.chk_perch.set_checked(config.enable_window_perch);
        self.chk_follow.set_checked(config.follow_active_window);
        self.chk_stay_put.set_checked(!config.autonomous_idle_play);
    }

    pub fn refresh_packs(&mut self, search_dirs: &[PathBuf], config: &AppConfig, lang: Lang) -> usize {
        for entry in self.pack_entries.drain(..) {
            match entry {
                PackMenuEntry::Simple { item, .. } => {
                    let _ = self.pack_submenu.remove(&item);
                }
                PackMenuEntry::WithOutfits { submenu, .. } => {
                    let _ = self.pack_submenu.remove(&submenu);
                }
            }
        }
        if let Some(empty) = self.pack_empty_item.take() {
            let _ = self.pack_submenu.remove(&empty);
        }
        let (entries, empty_item, count) =
            populate_pack_submenu(&self.pack_submenu, search_dirs, config, lang);
        self.pack_entries = entries;
        self.pack_empty_item = empty_item;
        count
    }

    pub fn sync_hud_menu(&self, config: &AppConfig, lang: Lang) {
        let s = tray_strings(lang);
        let mode = config.resolved_hud_mode();
        for (opt, item) in &self.hud_items {
            let base = match opt {
                HudDisplayMode::Always => s.hud_always,
                HudDisplayMode::Hover => s.hud_hover,
                HudDisplayMode::Hidden => s.hud_hidden,
            };
            let label = if *opt == mode {
                format!("✓ {base}")
            } else {
                base.to_string()
            };
            item.set_text(label);
        }
    }

    pub fn sync_pack_menu(&self, config: &AppConfig, lang: Lang) {
        let s = tray_strings(lang);
        for entry in &self.pack_entries {
            match entry {
                PackMenuEntry::Simple { manifest, item } => {
                    let pname = manifest.display_name(lang);
                    let label = if manifest.id == config.active_pack {
                        format!("✓ {pname}")
                    } else {
                        pname.to_string()
                    };
                    item.set_text(label);
                }
                PackMenuEntry::WithOutfits {
                    manifest,
                    submenu,
                    activate_item,
                    outfit_items,
                } => {
                    let is_active = manifest.id == config.active_pack;
                    let pname = manifest.display_name(lang);
                    let sub_label = if is_active {
                        format!("✓ {pname}")
                    } else {
                        pname.to_string()
                    };
                    submenu.set_text(sub_label);
                    let act_label = if is_active {
                        format!("✓ {}", s.pack_active_now)
                    } else {
                        s.pack_use_this.to_string()
                    };
                    activate_item.set_text(act_label);
                    let current_outfit = config.outfit_for_pack(&manifest.id);
                    for (opt, lbl, item) in outfit_items {
                        let base = lbl.text(lang);
                        let label = if *opt == current_outfit {
                            format!("✓ {base}")
                        } else {
                            base
                        };
                        item.set_text(label);
                    }
                }
            }
        }
    }

    pub fn apply_language(
        &self,
        lang: Lang,
        setting: LangSetting,
        config: &AppConfig,
        active_display_name: &str,
    ) {
        let s = tray_strings(lang);
        let _ = self._tray.set_tooltip(Some(tray_tooltip(active_display_name, lang)));
        self.pack_submenu.set_text(s.pack_submenu);
        self.settings_submenu.set_text(s.settings_submenu);
        self.lang_submenu.set_text(s.lang_submenu);
        if let Some(empty) = &self.pack_empty_item {
            empty.set_text(s.default_pack);
        }
        self.sync_pack_menu(config, lang);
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
        self.hud_submenu.set_text(s.hud_submenu);
        self.sync_hud_menu(config, lang);
        self.chk_mute_bubbles.set_text(s.mute_bubbles);
        self.chk_privacy.set_text(s.privacy_mode);
        self.chk_click_through.set_text(s.click_through);
        self.chk_perch.set_text(s.perch);
        self.chk_follow.set_text(s.follow_active);
        self.chk_stay_put.set_text(s.stay_put);
        self.item_corner.set_text(s.reset_corner);
        self.item_rescan_packs.set_text(s.rescan_packs);
        self.item_focus.set_text(s.focus_agy);
        self.item_sleep.set_text(s.sleep_wake);
        self.item_quota.set_text(s.refresh_quota);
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
    let id_hud_always = MenuId::new("hud:always");
    let id_hud_hover = MenuId::new("hud:hover");
    let id_hud_hidden = MenuId::new("hud:hidden");
    let id_mute_bubbles = MenuId::new("toggle_mute_bubbles");
    let id_privacy = MenuId::new("toggle_privacy_mode");
    let id_click_through = MenuId::new("toggle_click_through");
    let id_perch = MenuId::new("toggle_perch");
    let id_follow = MenuId::new("toggle_follow");
    let id_auto_play = MenuId::new("toggle_autonomous_play");
    let id_corner = MenuId::new("reset_corner");
    let id_rescan_packs = MenuId::new("rescan_packs");
    let id_reload = MenuId::new("reload_dialogue");
    let id_focus = MenuId::new("focus_agy");
    let id_sleep = MenuId::new("toggle_sleep");
    let id_quota = MenuId::new("refresh_quota");
    let id_lang_auto = MenuId::new("lang:auto");
    let id_lang_zh = MenuId::new("lang:zh");
    let id_lang_en = MenuId::new("lang:en");
    let id_quit = MenuId::new("quit");

    let pack_submenu = Submenu::new(s.pack_submenu, true);
    let (pack_entries, pack_empty_item, _) =
        populate_pack_submenu(&pack_submenu, search_dirs, config, lang);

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
    let hud_submenu = Submenu::new(s.hud_submenu, true);
    let cur_hud = config.resolved_hud_mode();
    let hud_label = |mode: HudDisplayMode, base: &str| {
        if cur_hud == mode {
            format!("✓ {base}")
        } else {
            base.to_string()
        }
    };
    let mi_hud_always = MenuItem::with_id(
        id_hud_always.clone(),
        hud_label(HudDisplayMode::Always, s.hud_always),
        true,
        None,
    );
    let mi_hud_hover = MenuItem::with_id(
        id_hud_hover.clone(),
        hud_label(HudDisplayMode::Hover, s.hud_hover),
        true,
        None,
    );
    let mi_hud_hidden = MenuItem::with_id(
        id_hud_hidden.clone(),
        hud_label(HudDisplayMode::Hidden, s.hud_hidden),
        true,
        None,
    );
    let _ = hud_submenu.append(&mi_hud_always);
    let _ = hud_submenu.append(&mi_hud_hover);
    let _ = hud_submenu.append(&mi_hud_hidden);
    let hud_items = [
        (HudDisplayMode::Always, mi_hud_always),
        (HudDisplayMode::Hover, mi_hud_hover),
        (HudDisplayMode::Hidden, mi_hud_hidden),
    ];
    let chk_mute_bubbles = CheckMenuItem::with_id(
        id_mute_bubbles.clone(),
        s.mute_bubbles,
        true,
        config.mute_bubbles,
        None,
    );
    let chk_privacy = CheckMenuItem::with_id(
        id_privacy.clone(),
        s.privacy_mode,
        true,
        config.privacy_mode,
        None,
    );
    let chk_click_through = CheckMenuItem::with_id(
        id_click_through.clone(),
        s.click_through,
        true,
        false,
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
    let item_rescan_packs =
        MenuItem::with_id(id_rescan_packs.clone(), s.rescan_packs, true, None);
    let item_focus = MenuItem::with_id(id_focus.clone(), s.focus_agy, true, None);
    let item_sleep = MenuItem::with_id(id_sleep.clone(), s.sleep_wake, true, None);
    let item_quota = MenuItem::with_id(id_quota.clone(), s.refresh_quota, true, None);
    let item_reload = MenuItem::with_id(id_reload.clone(), s.reload_dialogue, true, None);
    let item_quit = MenuItem::with_id(id_quit.clone(), s.quit, true, None);

    let settings_submenu = Submenu::new(s.settings_submenu, true);
    let _ = settings_submenu.append(&hud_submenu);
    let _ = settings_submenu.append(&lang_submenu);
    let _ = settings_submenu.append(&PredefinedMenuItem::separator());
    let _ = settings_submenu.append(&chk_top);
    let _ = settings_submenu.append(&chk_perch);
    let _ = settings_submenu.append(&chk_follow);
    let _ = settings_submenu.append(&chk_stay_put);
    let _ = settings_submenu.append(&PredefinedMenuItem::separator());
    let _ = settings_submenu.append(&chk_mute_bubbles);
    let _ = settings_submenu.append(&chk_privacy);
    let _ = settings_submenu.append(&chk_click_through);
    let _ = settings_submenu.append(&PredefinedMenuItem::separator());
    let _ = settings_submenu.append(&item_quota);
    let _ = settings_submenu.append(&item_rescan_packs);
    let _ = settings_submenu.append(&item_reload);

    let menu = Menu::new();
    let _ = menu.append(&pack_submenu);
    let _ = menu.append(&settings_submenu);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_focus);
    let _ = menu.append(&item_vis);
    let _ = menu.append(&item_sleep);
    let _ = menu.append(&item_corner);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_quit);

    let proxy_tray = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = ev
        {
            let _ = proxy_tray.send_event(AppEvent::TrayClick);
        }
    }));

    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        let action = if ev.id == id_vis {
            Some(TrayAction::ToggleVisible)
        } else if ev.id == id_top {
            Some(TrayAction::ToggleAlwaysOnTop)
        } else if ev.id == id_hud_always {
            Some(TrayAction::SetHudMode(HudDisplayMode::Always))
        } else if ev.id == id_hud_hover {
            Some(TrayAction::SetHudMode(HudDisplayMode::Hover))
        } else if ev.id == id_hud_hidden {
            Some(TrayAction::SetHudMode(HudDisplayMode::Hidden))
        } else if ev.id == id_mute_bubbles {
            Some(TrayAction::ToggleMuteBubbles)
        } else if ev.id == id_privacy {
            Some(TrayAction::TogglePrivacyMode)
        } else if ev.id == id_click_through {
            Some(TrayAction::ToggleClickThrough)
        } else if ev.id == id_perch {
            Some(TrayAction::TogglePerch)
        } else if ev.id == id_follow {
            Some(TrayAction::ToggleFollowActive)
        } else if ev.id == id_auto_play {
            Some(TrayAction::ToggleAutonomousPlay)
        } else if ev.id == id_corner {
            Some(TrayAction::ResetCorner)
        } else if ev.id == id_rescan_packs {
            Some(TrayAction::RescanPacks)
        } else if ev.id == id_reload {
            Some(TrayAction::ReloadDialogue)
        } else if ev.id == id_focus {
            Some(TrayAction::FocusAntigravity)
        } else if ev.id == id_sleep {
            Some(TrayAction::ToggleSleep)
        } else if ev.id == id_quota {
            Some(TrayAction::RefreshQuota)
        } else if ev.id == id_lang_auto {
            Some(TrayAction::SwitchLanguage(LangSetting::Auto))
        } else if ev.id == id_lang_zh {
            Some(TrayAction::SwitchLanguage(LangSetting::Zh))
        } else if ev.id == id_lang_en {
            Some(TrayAction::SwitchLanguage(LangSetting::En))
        } else if ev.id == id_quit {
            Some(TrayAction::Quit)
        } else if let Some(pid) = ev.id.as_ref().strip_prefix("pack:") {
            Some(TrayAction::SwitchPack(pid.to_string()))
        } else if let Some(rest) = ev.id.as_ref().strip_prefix("pack_outfit:") {
            rest.rsplit_once(':').map(|(pid, suffix)| {
                let outfit = OutfitSetting::from_str_id(suffix);
                TrayAction::SwitchPackOutfit(pid.to_string(), outfit)
            })
        } else {
            None
        };
        if let Some(a) = action {
            let _ = proxy.send_event(AppEvent::TrayMenu(a));
        }
    }));

    // Critical on Windows: tray-icon defaults menu_on_left_click=true which swallows Left+Up.
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(tray_tooltip(pack_display_name, lang))
        .with_icon(icon)
        .build()
        .map_err(|e| format!("build tray icon: {e}"))?;

    Ok(TrayHandle {
        _tray: tray,
        pack_submenu,
        settings_submenu,
        hud_submenu,
        lang_submenu,
        pack_entries,
        pack_empty_item,
        hud_items,
        lang_items,
        item_vis,
        chk_top,
        chk_mute_bubbles,
        chk_privacy,
        chk_click_through,
        chk_perch,
        chk_follow,
        chk_stay_put,
        item_corner,
        item_rescan_packs,
        item_focus,
        item_sleep,
        item_quota,
        item_reload,
        item_quit,
    })
}

fn populate_pack_submenu(
    pack_submenu: &Submenu,
    search_dirs: &[PathBuf],
    config: &AppConfig,
    lang: Lang,
) -> (Vec<PackMenuEntry>, Option<MenuItem>, usize) {
    let s = tray_strings(lang);
    let packs = discover_packs_in(search_dirs);
    let mut pack_entries = Vec::new();
    let mut pack_empty_item = None;

    for pack in packs {
        let Ok(src) = PackSource::open(&pack.dir) else {
            continue;
        };
        let rig_rel = resolve_rig_rel(&src, Some(&pack.manifest));
        let Ok(rig_raw) = src.read_to_string(&rig_rel) else {
            continue;
        };
        let Ok(rig) = toml::from_str::<RigConfig>(&rig_raw) else {
            continue;
        };
        let pid = pack.manifest.id.clone();
        let pname = pack.manifest.display_name(lang).to_string();
        let is_active = pid == config.active_pack;
        let label = if is_active {
            format!("✓ {pname}")
        } else {
            pname
        };
        let menu_id = MenuId::new(format!("pack:{pid}"));
        if rig.has_outfits() {
            let submenu = Submenu::new(label, true);
            let act_label = if is_active {
                format!("✓ {}", s.pack_active_now)
            } else {
                s.pack_use_this.to_string()
            };
            let activate_item = MenuItem::with_id(menu_id, act_label, true, None);
            let _ = submenu.append(&activate_item);
            let _ = submenu.append(&PredefinedMenuItem::separator());

            let cur_outfit = config.outfit_for_pack(&pid);
            let mut outfit_items = Vec::new();
            let mut push_outfit = |setting: OutfitSetting, lbl: OutfitMenuLabel| {
                let oid = MenuId::new(format!("pack_outfit:{pid}:{}", setting.as_str()));
                let base = lbl.text(lang);
                let ol = if cur_outfit == setting {
                    format!("✓ {base}")
                } else {
                    base
                };
                let mi = MenuItem::with_id(oid, ol, true, None);
                let _ = submenu.append(&mi);
                outfit_items.push((setting, lbl, mi));
            };

            if rig.has_winter_outfit() {
                push_outfit(OutfitSetting::Auto, OutfitMenuLabel::SeasonalAuto);
                push_outfit(OutfitSetting::Default, OutfitMenuLabel::SeasonalDefault);
                push_outfit(OutfitSetting::Winter, OutfitMenuLabel::SeasonalWinter);
            } else {
                push_outfit(OutfitSetting::Auto, OutfitMenuLabel::ModelAuto);
                push_outfit(OutfitSetting::Default, OutfitMenuLabel::OriginalDefault);
                for spec in rig.outfits {
                    let setting = OutfitSetting::from_str_id(&spec.id);
                    push_outfit(setting, OutfitMenuLabel::Named(spec));
                }
            }

            let _ = pack_submenu.append(&submenu);
            pack_entries.push(PackMenuEntry::WithOutfits {
                manifest: pack.manifest,
                submenu,
                activate_item,
                outfit_items,
            });
        } else {
            let item = MenuItem::with_id(menu_id, label, true, None);
            let _ = pack_submenu.append(&item);
            pack_entries.push(PackMenuEntry::Simple {
                manifest: pack.manifest,
                item,
            });
        }
    }

    let count = pack_entries.len();
    if count == 0 {
        let empty = MenuItem::new(s.default_pack, false, None);
        let _ = pack_submenu.append(&empty);
        pack_empty_item = Some(empty);
    }
    (pack_entries, pack_empty_item, count)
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
