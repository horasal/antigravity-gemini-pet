use serde::{Deserialize, Serialize};

/// Concrete UI and dialogue runtime language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

/// User-configured language preference persisted in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangSetting {
    #[default]
    Auto,
    Zh,
    En,
}

impl LangSetting {
    pub fn resolve(self) -> Lang {
        match self {
            Self::Auto => detect_system_lang(),
            Self::Zh => Lang::Zh,
            Self::En => Lang::En,
        }
    }
}

/// Detect the active OS UI language without extra crate dependencies.
pub fn detect_system_lang() -> Lang {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        // Win32 primary language ID occupies low 10 bits; 0x04 = LANG_CHINESE.
        if (lang_id & 0x03FF) == 0x04 {
            return Lang::Zh;
        }
        return Lang::En;
    }
    #[cfg(not(target_os = "windows"))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                let lower = val.to_ascii_lowercase();
                if !lower.is_empty() {
                    return if lower.starts_with("zh") {
                        Lang::Zh
                    } else {
                        Lang::En
                    };
                }
            }
        }
        Lang::En
    }
}

/// Infer whether a dialogue file is Chinese or English from its filename/path hint.
pub fn infer_corpus_lang(path_hint: &str, fallback: Lang) -> Lang {
    let base = path_hint
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path_hint)
        .to_ascii_lowercase();
    if base.starts_with("zh") || base.contains("_zh") || base.contains("-zh") {
        Lang::Zh
    } else if base.starts_with("en") || base.contains("_en") || base.contains("-en") {
        Lang::En
    } else {
        fallback
    }
}

/// Localize thinking effort badges produced by `transcript::extract_thinking_effort`.
pub fn localize_effort(effort: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => effort.to_string(),
        Lang::En => match effort {
            "极高" => "XHigh".into(),
            "高" => "High".into(),
            "中" => "Med".into(),
            "低" => "Low".into(),
            "极速" => "Fast".into(),
            other => other.to_string(),
        },
    }
}

/// Localize canonical status labels emitted by `transcript.rs` for HUD / grammar rendering.
pub fn localize_live_status(status: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => status.to_string(),
        Lang::En => {
            if let Some(rest) = status.strip_prefix("步骤 ") {
                return format!("Step {rest}");
            }
            if let Some(rest) = status.strip_prefix("修改 ") {
                return format!("Edit {rest}");
            }
            if let Some(rest) = status.strip_prefix("写入 ") {
                return format!("Write {rest}");
            }
            match status {
                "思考中…" => "Thinking…".into(),
                "步骤出错" => "Step Error".into(),
                "命令报错" => "Cmd Error".into(),
                "等待确认" => "Awaiting Input".into(),
                "开始执行" => "Executing…".into(),
                "复核方案" => "Reviewing…".into(),
                "运行命令" => "Running cmd".into(),
                "子任务协作" => "Subagent…".into(),
                "阅读源码中" => "Reading code".into(),
                "检索资料中" => "Searching web".into(),
                other => other.to_string(),
            }
        }
    }
}

/// Localize canonical reset countdown strings emitted by `quota.rs`.
pub fn localize_reset_label(reset: &str, lang: Lang) -> &str {
    if lang == Lang::En && reset == "即将刷新" {
        "Soon"
    } else {
        reset
    }
}

pub fn hero_5h_fallback(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "余量",
        Lang::En => "Left",
    }
}

pub fn hud_weekly_label(pct: Option<i32>, lang: Lang) -> String {
    match (lang, pct) {
        (Lang::Zh, Some(w)) => format!("周限 {w}%"),
        (Lang::Zh, None) => "周限 —".into(),
        (Lang::En, Some(w)) => format!("Wk {w}%"),
        (Lang::En, None) => "Wk —".into(),
    }
}

pub fn hud_active_sessions_badge(count: usize, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{count}会话"),
        Lang::En => format!("{count} sess"),
    }
}

pub fn hud_today_sessions_footer(count: usize, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("今日 {count} 会话"),
        Lang::En => format!("{count} today"),
    }
}

pub fn hud_detail_tools_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "工具调用",
        Lang::En => "Tool calls",
    }
}

pub fn hud_detail_tools_value(count: u32, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{count} 次"),
        Lang::En => format!("{count}"),
    }
}

pub fn hud_detail_io_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "输入 / 输出",
        Lang::En => "In / Out",
    }
}

pub fn hud_detail_3p_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "3P 5h / 周",
        Lang::En => "3P 5h / Wk",
    }
}

pub fn hud_detail_sessions_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "会话 活跃/今日",
        Lang::En => "Sess Act/Day",
    }
}

pub fn hud_detail_weekly_reset_label(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "周限重置",
        Lang::En => "Wk Reset",
    }
}

pub fn menu_stay_put(stay_put: bool, lang: Lang) -> &'static str {
    match (lang, stay_put) {
        (Lang::Zh, true) => "允许漫游",
        (Lang::Zh, false) => "待在原地",
        (Lang::En, true) => "Roam",
        (Lang::En, false) => "Stay Put",
    }
}

pub fn menu_focus_agy(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "唤起AGY",
        Lang::En => "Open AGY",
    }
}

pub fn menu_toggle_hud(mode: crate::config::HudDisplayMode, lang: Lang) -> &'static str {
    use crate::config::HudDisplayMode;
    match (lang, mode) {
        (Lang::Zh, HudDisplayMode::Always) => "HUD: 常显",
        (Lang::Zh, HudDisplayMode::Hover) => "HUD: 悬停",
        (Lang::Zh, HudDisplayMode::Hidden) => "HUD: 隐藏",
        (Lang::En, HudDisplayMode::Always) => "HUD: On",
        (Lang::En, HudDisplayMode::Hover) => "HUD: Hover",
        (Lang::En, HudDisplayMode::Hidden) => "HUD: Off",
    }
}

pub fn menu_toggle_sleep(sleeping: bool, lang: Lang) -> &'static str {
    match (lang, sleeping) {
        (Lang::Zh, true) => "唤醒她",
        (Lang::Zh, false) => "休眠",
        (Lang::En, true) => "Wake",
        (Lang::En, false) => "Sleep",
    }
}

pub fn menu_say_something(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "说句话",
        Lang::En => "Say Hi",
    }
}

pub fn menu_quit_bye(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "告别退出",
        Lang::En => "Say Bye",
    }
}

pub fn perch_hint_label(locked: bool, lang: Lang) -> &'static str {
    match (lang, locked) {
        (Lang::Zh, true) => "松手坐下",
        (Lang::Zh, false) => "靠近窗顶可坐下",
        (Lang::En, true) => "Drop to Perch",
        (Lang::En, false) => "Near Top Edge",
    }
}

pub fn side_peek_hint_label(locked: bool, lang: Lang) -> &'static str {
    match (lang, locked) {
        (Lang::Zh, true) => "松手扒窗偷看",
        (Lang::Zh, false) => "靠近窗侧可偷看",
        (Lang::En, true) => "Drop to Peek",
        (Lang::En, false) => "Near Side Edge",
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TrayStrings {
    pub pack_submenu: &'static str,
    pub default_pack: &'static str,
    pub pack_use_this: &'static str,
    pub pack_active_now: &'static str,
    pub outfit_auto: &'static str,
    pub outfit_default: &'static str,
    pub outfit_winter: &'static str,
    pub lang_submenu: &'static str,
    pub lang_auto: &'static str,
    pub lang_zh: &'static str,
    pub lang_en: &'static str,
    pub visible: &'static str,
    pub always_on_top: &'static str,
    pub hud_submenu: &'static str,
    pub hud_always: &'static str,
    pub hud_hover: &'static str,
    pub hud_hidden: &'static str,
    pub mute_bubbles: &'static str,
    pub perch: &'static str,
    pub follow_active: &'static str,
    pub stay_put: &'static str,
    pub reset_corner: &'static str,
    pub focus_agy: &'static str,
    pub sleep_wake: &'static str,
    pub refresh_quota: &'static str,
    pub hud_easter: &'static str,
    pub reload_dialogue: &'static str,
    pub quit: &'static str,
}

pub fn tray_strings(lang: Lang) -> TrayStrings {
    match lang {
        Lang::Zh => TrayStrings {
            pack_submenu: "切换角色包",
            default_pack: "默认 (哈基米)",
            pack_use_this: "切换到此角色包",
            pack_active_now: "当前已启用",
            outfit_auto: "装扮：自动 (节日/冬装)",
            outfit_default: "装扮：日常服",
            outfit_winter: "装扮：冬季棉袄",
            lang_submenu: "语言 / Language",
            lang_auto: "跟随系统 (Auto)",
            lang_zh: "中文",
            lang_en: "English",
            visible: "显示 / 隐藏桌宠",
            always_on_top: "始终置顶",
            hud_submenu: "状态 HUD",
            hud_always: "常显",
            hud_hover: "悬停延时浮现",
            hud_hidden: "隐藏",
            mute_bubbles: "安静陪伴（静音气泡）",
            perch: "允许窗口吸附",
            follow_active: "跟随活跃窗口",
            stay_put: "待在原地（不乱跑）",
            reset_corner: "回到所在屏幕右下角",
            focus_agy: "唤起 Antigravity",
            sleep_wake: "休眠 / 唤醒",
            refresh_quota: "刷新配额 (agy)",
            hud_easter: "✨ 调试校准 HUD 彩蛋 (5h)",
            reload_dialogue: "重载吐槽词库",
            quit: "退出哈基米桌宠",
        },
        Lang::En => TrayStrings {
            pack_submenu: "Character Pack",
            default_pack: "Default (gemini-chan)",
            pack_use_this: "Switch to This Pack",
            pack_active_now: "Active Pack",
            outfit_auto: "Outfit: Auto (Seasonal)",
            outfit_default: "Outfit: Everyday",
            outfit_winter: "Outfit: Festive Winter",
            lang_submenu: "语言 / Language",
            lang_auto: "Auto (System)",
            lang_zh: "中文",
            lang_en: "English",
            visible: "Show / Hide Pet",
            always_on_top: "Always on Top",
            hud_submenu: "Status HUD",
            hud_always: "Always Show",
            hud_hover: "Reveal on Hover",
            hud_hidden: "Hidden",
            mute_bubbles: "Quiet Mode (Mute Bubbles)",
            perch: "Window Perching",
            follow_active: "Follow Active Window",
            stay_put: "Stay Put (No Roam)",
            reset_corner: "Reset to Corner",
            focus_agy: "Open Antigravity",
            sleep_wake: "Sleep / Wake",
            refresh_quota: "Refresh Quota (agy)",
            hud_easter: "✨ HUD Calibration Test (5h)",
            reload_dialogue: "Reload Dialogue",
            quit: "Quit gemini-chan",
        },
    }
}

pub fn tray_tooltip(display_name: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{display_name} 桌宠"),
        Lang::En => format!("{display_name} Pet"),
    }
}

pub fn fallback_stay_put(stay_put: bool, lang: Lang) -> &'static str {
    match (lang, stay_put) {
        (Lang::Zh, true) => "已开启待在原地，暂时不会乱跑了。",
        (Lang::Zh, false) => "已允许漫游，稍后继续自由活动。",
        (Lang::En, true) => "Staying put for now.",
        (Lang::En, false) => "Free roaming enabled.",
    }
}

pub fn fallback_focus_agy(found: bool, lang: Lang) -> &'static str {
    match (lang, found) {
        (Lang::Zh, true) => "已为你切回 Antigravity 窗口。",
        (Lang::Zh, false) => "桌面没找到正在运行的 Antigravity 窗口。",
        (Lang::En, true) => "Switched focus back to Antigravity.",
        (Lang::En, false) => "No running Antigravity window found.",
    }
}

pub fn fallback_always_on_top(enabled: bool, lang: Lang) -> &'static str {
    match (lang, enabled) {
        (Lang::Zh, true) => "已开启始终置顶。",
        (Lang::Zh, false) => "已取消始终置顶（停靠窗口时仍会自动跟随该窗口层级）。",
        (Lang::En, true) => "Always-on-top enabled.",
        (Lang::En, false) => "Always-on-top off (still follows perched windows).",
    }
}

pub fn fallback_perch(enabled: bool, lang: Lang) -> &'static str {
    match (lang, enabled) {
        (Lang::Zh, true) => "已开启窗口吸附，拖到窗口上沿即可停靠。",
        (Lang::Zh, false) => "已关闭窗口吸附。",
        (Lang::En, true) => "Window perching enabled — drag onto a titlebar.",
        (Lang::En, false) => "Window perching disabled.",
    }
}

pub fn fallback_follow_active(enabled: bool, lang: Lang) -> &'static str {
    match (lang, enabled) {
        (Lang::Zh, true) => "已开启跟随活跃窗口。",
        (Lang::Zh, false) => "已固定停靠当前窗口。",
        (Lang::En, true) => "Following the active window.",
        (Lang::En, false) => "Locked to current window.",
    }
}

pub fn fallback_dialogue_reloaded(auto: bool, lang: Lang) -> &'static str {
    match (lang, auto) {
        (Lang::Zh, false) => "词库已热重载。",
        (Lang::Zh, true) => "检测到词库更新，已自动热重载。",
        (Lang::En, false) => "Dialogue corpus reloaded.",
        (Lang::En, true) => "Dialogue updated and hot-reloaded.",
    }
}

pub fn fallback_dialogue_syntax_error(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "词库 TOML 好像有语法错误，已保留旧词库。",
        Lang::En => "Dialogue TOML syntax error; keeping previous corpus.",
    }
}

pub fn fallback_switch_pack_ok(display_name: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("已切换角色包：{display_name}"),
        Lang::En => format!("Switched character pack: {display_name}"),
    }
}

pub fn fallback_switch_pack_err(err: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("切换角色包失败：{err}"),
        Lang::En => format!("Failed to switch pack: {err}"),
    }
}

pub fn fallback_lang_switched(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "已切换界面与角色语言为中文。",
        Lang::En => "Switched language to English.",
    }
}

pub fn fallback_outfit_switched(outfit: crate::config::OutfitSetting, lang: Lang) -> &'static str {
    match (lang, outfit) {
        (Lang::Zh, crate::config::OutfitSetting::Auto) => "已切换为自动季节装扮。",
        (Lang::Zh, crate::config::OutfitSetting::Default) => "已换回日常服。",
        (Lang::Zh, crate::config::OutfitSetting::Winter) => "已换上冬季棉袄！",
        (Lang::En, crate::config::OutfitSetting::Auto) => "Outfit set to seasonal auto.",
        (Lang::En, crate::config::OutfitSetting::Default) => "Switched to everyday outfit.",
        (Lang::En, crate::config::OutfitSetting::Winter) => "Switched to festive winter outfit!",
    }
}

pub fn fallback_hud_mode(mode: crate::config::HudDisplayMode, lang: Lang) -> &'static str {
    use crate::config::HudDisplayMode;
    match (lang, mode) {
        (Lang::Zh, HudDisplayMode::Always) => "状态 HUD 已设为常显。",
        (Lang::Zh, HudDisplayMode::Hover) => "状态 HUD 已设为悬停延时浮现，把鼠标停在我身上就会显示哦。",
        (Lang::Zh, HudDisplayMode::Hidden) => "已隐藏状态 HUD。",
        (Lang::En, HudDisplayMode::Always) => "Status HUD set to always show.",
        (Lang::En, HudDisplayMode::Hover) => "Status HUD set to reveal on hover.",
        (Lang::En, HudDisplayMode::Hidden) => "Status HUD hidden.",
    }
}

pub fn fallback_mute_bubbles(muted: bool, lang: Lang) -> &'static str {
    match (lang, muted) {
        (Lang::Zh, false) => "取消安静陪伴啦，本喵又能开口陪你唠嗑咯~",
        (Lang::En, false) => "Quiet mode off — back to chatting with you~",
        (_, true) => "",
    }
}

pub fn fallback_farewell(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "拜拜喵~ 下次写代码再叫我哦！",
        Lang::En => "Bye-bye! Call me next time you code~",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_setting_explicit_resolves_directly() {
        assert_eq!(LangSetting::Zh.resolve(), Lang::Zh);
        assert_eq!(LangSetting::En.resolve(), Lang::En);
        assert_eq!(Lang::Zh.code(), "zh");
        assert_eq!(Lang::En.code(), "en");
    }

    #[test]
    fn infer_corpus_lang_detects_zh_and_en_names() {
        assert_eq!(infer_corpus_lang("dialogue/zh_cn_hakimi.toml", Lang::En), Lang::Zh);
        assert_eq!(infer_corpus_lang("pack.zip!/dialogue/en_wuning.toml", Lang::Zh), Lang::En);
        assert_eq!(infer_corpus_lang("dialogue/custom.toml", Lang::En), Lang::En);
    }

    #[test]
    fn localizes_effort_and_canonical_live_status() {
        assert_eq!(localize_effort("极高", Lang::En), "XHigh");
        assert_eq!(localize_effort("极高", Lang::Zh), "极高");
        assert_eq!(localize_live_status("思考中…", Lang::En), "Thinking…");
        assert_eq!(localize_live_status("修改 main.rs", Lang::En), "Edit main.rs");
        assert_eq!(localize_live_status("步骤 3/7", Lang::En), "Step 3/7");
        assert_eq!(localize_live_status("Running tests", Lang::En), "Running tests");
    }
}
