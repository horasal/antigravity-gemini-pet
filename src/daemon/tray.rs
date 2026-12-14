use crate::config::AppConfig;
use crate::daemon::AppEvent;
use crate::pack_source::PackSource;
use crate::rig_schema::discover_packs_in;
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
    Quit,
}

pub struct TrayHandle {
    _tray: TrayIcon,
    pack_items: Vec<(String, String, MenuItem)>,
    chk_top: CheckMenuItem,
    chk_rings: CheckMenuItem,
    chk_perch: CheckMenuItem,
    chk_follow: CheckMenuItem,
    chk_stay_put: CheckMenuItem,
}

impl TrayHandle {
    pub fn update_pack_identity(
        &self,
        pack: &PackSource,
        pack_icon_rel: &str,
        active_pack_id: &str,
        display_name: &str,
        search_dirs: &[PathBuf],
    ) {
        if let Ok(icon) = load_tray_icon(pack, pack_icon_rel, search_dirs) {
            let _ = self._tray.set_icon(Some(icon));
        }
        let _ = self._tray.set_tooltip(Some(format!("{display_name} 桌宠")));
        for (pid, pname, item) in &self.pack_items {
            let label = if pid == active_pack_id {
                format!("✓ {pname}")
            } else {
                pname.clone()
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
}

pub fn init_tray(
    pack: &PackSource,
    pack_icon_rel: &str,
    pack_display_name: &str,
    search_dirs: &[PathBuf],
    config: &AppConfig,
    proxy: EventLoopProxy<AppEvent>,
) -> Result<TrayHandle, String> {
    let icon = load_tray_icon(pack, pack_icon_rel, search_dirs)?;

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
    let id_quit = MenuId::new("quit");

    let packs = discover_packs_in(search_dirs);
    let pack_submenu = Submenu::new("切换角色包", true);
    let mut pack_ids: Vec<(MenuId, String)> = Vec::new();
    let mut pack_items: Vec<(String, String, MenuItem)> = Vec::new();
    if packs.is_empty() {
        let _ = pack_submenu.append(&MenuItem::new("默认 (哈基米)", false, None));
    } else {
        for pack in packs {
            let Ok(src) = PackSource::open(&pack.dir) else {
                continue;
            };
            if !src.exists(&pack.manifest.rig) {
                continue;
            }
            let pid = pack.manifest.id.clone();
            let pname = pack.manifest.name.clone();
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
                pname.clone()
            };
            let item = MenuItem::with_id(menu_id.clone(), label, true, None);
            let _ = pack_submenu.append(&item);
            pack_ids.push((menu_id, pid.clone()));
            pack_items.push((pid, pname, item));
        }
    }

    let chk_top = CheckMenuItem::with_id(
        id_top.clone(),
        "始终置顶",
        true,
        config.always_on_top,
        None,
    );
    let chk_rings = CheckMenuItem::with_id(
        id_rings.clone(),
        "显示状态 HUD",
        true,
        config.show_rings,
        None,
    );
    let chk_perch = CheckMenuItem::with_id(
        id_perch.clone(),
        "允许窗口吸附",
        true,
        config.enable_window_perch,
        None,
    );
    let chk_follow = CheckMenuItem::with_id(
        id_follow.clone(),
        "跟随活跃窗口",
        true,
        config.follow_active_window,
        None,
    );
    let chk_stay_put = CheckMenuItem::with_id(
        id_auto_play.clone(),
        "待在原地（不乱跑）",
        true,
        !config.autonomous_idle_play,
        None,
    );

    let menu = Menu::new();
    let _ = menu.append(&MenuItem::with_id(id_vis.clone(), "显示 / 隐藏桌宠", true, None));
    let _ = menu.append(&chk_top);
    let _ = menu.append(&chk_rings);
    let _ = menu.append(&chk_perch);
    let _ = menu.append(&chk_follow);
    let _ = menu.append(&chk_stay_put);
    let _ = menu.append(&MenuItem::with_id(id_corner.clone(), "回到所在屏幕右下角", true, None));
    let _ = menu.append(&pack_submenu);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id(id_focus.clone(), "唤起 Antigravity", true, None));
    let _ = menu.append(&MenuItem::with_id(id_sleep.clone(), "休眠 / 唤醒", true, None));
    let _ = menu.append(&MenuItem::with_id(id_quota.clone(), "刷新配额 (agy)", true, None));
    let _ = menu.append(&MenuItem::with_id(
        id_easter.clone(),
        "✨ 调试校准 HUD 彩蛋 (5h)",
        true,
        None,
    ));
    let _ = menu.append(&MenuItem::with_id(id_reload.clone(), "重载吐槽词库", true, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id(id_quit.clone(), "退出哈基米桌宠", true, None));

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
        .with_tooltip(format!("{pack_display_name} 桌宠"))
        .with_icon(icon)
        .build()
        .map_err(|e| format!("build tray icon: {e}"))?;

    Ok(TrayHandle {
        _tray: tray,
        pack_items,
        chk_top,
        chk_rings,
        chk_perch,
        chk_follow,
        chk_stay_put,
    })
}

fn load_tray_icon(
    pack: &PackSource,
    pack_icon_rel: &str,
    search_dirs: &[PathBuf],
) -> Result<Icon, String> {
    let mut icon_imgs = Vec::new();
    if let Ok(img) = pack.load_rgba_image(pack_icon_rel) {
        icon_imgs.push(img);
    } else if pack_icon_rel != "icon.png" {
        if let Ok(img) = pack.load_rgba_image("icon.png") {
            icon_imgs.push(img);
        }
    }
    if icon_imgs.is_empty() {
        for dir in search_dirs {
            if let Some(assets_root) = dir.parent() {
                let legacy = assets_root.join("chibi").join("icon.png");
                if legacy.exists() {
                    if let Ok(img) = image::open(&legacy).map(|i| i.to_rgba8()) {
                        icon_imgs.push(img);
                        break;
                    }
                }
            }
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
