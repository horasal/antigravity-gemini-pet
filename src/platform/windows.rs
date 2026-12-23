use crate::platform::{
    DesktopPlatform, FocusResult, IdlePlaySpot, IdlePlaySpotKind, PerchTarget, ScreenRect,
    SideEdge, SidePerchTarget,
};
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GA_ROOTOWNER, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE,
    GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetLayeredWindowAttributes,
    GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SM_SWAPBUTTON, SPI_GETWORKAREA, SW_RESTORE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowLongW, SetWindowPos, ShowWindow, SystemParametersInfoW, GetSystemMetrics,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

pub struct WindowsPlatform;

impl DesktopPlatform for WindowsPlatform {
    fn apply_overlay_styles(&self, self_hwnd: isize) {
        if self_hwnd == 0 {
            return;
        }
        unsafe {
            let hwnd = HWND(self_hwnd as *mut c_void);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let desired = ex | (WS_EX_TOOLWINDOW.0 as i32);
            if desired != ex {
                SetWindowLongW(hwnd, GWL_EXSTYLE, desired);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    fn set_always_on_top(&self, self_hwnd: isize, on_top: bool) {
        if self_hwnd == 0 {
            return;
        }
        unsafe {
            let hwnd = HWND(self_hwnd as *mut c_void);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let is_top = (ex & (WS_EX_TOPMOST.0 as i32)) != 0;
            if is_top == on_top {
                return;
            }
            let z_after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                hwnd,
                Some(z_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn sync_perch_z_order(&self, self_hwnd: isize, target_hwnd: isize, pet_bounds: ScreenRect) -> bool {
        if self_hwnd == 0 || target_hwnd == 0 || self_hwnd == target_hwnd {
            return false;
        }
        unsafe {
            let self_h = HWND(self_hwnd as *mut c_void);
            let target_h = HWND(target_hwnd as *mut c_void);
            if !IsWindow(Some(target_h)).as_bool() {
                return false;
            }

            let self_topmost = is_topmost_hwnd(self_h);
            let pet_probe = inflate_rect(pet_bounds, 12);

            // Walk upward in Z-order above target_h looking strictly for windows overlapping
            // the pet/HUD itself (ignoring transparent overlays and target-owned popups).
            let mut cur = target_h;
            let mut pet_covering: Option<(HWND, bool)> = None;
            let mut anchors_between: Vec<(HWND, bool)> = Vec::new();
            let mut self_above_target = false;
            let mut self_below_pet_cover = false;
            let mut fully_occluded = false;

            for _ in 0..2048 {
                let Ok(prev) = GetWindow(cur, GW_HWNDPREV) else {
                    break;
                };
                if prev.0.is_null() || prev == cur {
                    break;
                }
                if prev == self_h {
                    self_above_target = true;
                    if pet_covering.is_none() {
                        self_below_pet_cover = true;
                    }
                    cur = prev;
                    continue;
                }
                if !is_owned_by_target(prev, target_h) && is_candidate_window(prev) {
                    if let Some(cov_rect) = extended_bounds(prev) {
                        if cov_rect.width() >= 40 && cov_rect.height() >= 30 {
                            if pet_covering.is_none() {
                                let cov_topmost = is_topmost_hwnd(prev);
                                if rects_overlap(cov_rect, pet_probe) {
                                    pet_covering = Some((prev, cov_topmost));
                                } else if anchors_between.len() < 24 {
                                    anchors_between.push((prev, cov_topmost));
                                }
                            }
                            if !fully_occluded && rect_contains(cov_rect, pet_bounds) {
                                let is_layered = (GetWindowLongW(prev, GWL_EXSTYLE)
                                    & (WS_EX_LAYERED.0 as i32))
                                    != 0;
                                if !is_layered {
                                    fully_occluded = true;
                                }
                            }
                            if pet_covering.is_some() && fully_occluded {
                                break;
                            }
                        }
                    }
                }
                cur = prev;
            }

            match decide_perch_z_action(
                self_topmost,
                self_above_target,
                self_below_pet_cover,
                pet_covering.map(|(h, top)| (h.0 as isize, top)),
            ) {
                PerchZAction::KeepCurrent => {}
                PerchZAction::PromoteTopmost => {
                    let _ = SetWindowPos(
                        self_h,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                PerchZAction::PlaceBehind {
                    anchor,
                    anchor_topmost,
                } => {
                    let anchor_h = HWND(anchor as *mut c_void);
                    let mut placed = try_place_behind(self_h, anchor_h, anchor_topmost, target_h);
                    if !placed {
                        for &(mid_h, mid_top) in anchors_between.iter().rev() {
                            if mid_top == anchor_topmost
                                && try_place_behind(self_h, mid_h, mid_top, target_h)
                            {
                                placed = true;
                                break;
                            }
                        }
                    }
                    if !placed && anchor_topmost {
                        let _ = SetWindowPos(
                            self_h,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            fully_occluded
        }
    }

    fn work_area(&self) -> ScreenRect {
        unsafe {
            let mut rect = RECT::default();
            let ok = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                Default::default(),
            );
            if ok.is_ok() {
                ScreenRect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                }
            } else {
                ScreenRect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                }
            }
        }
    }

    fn monitor_bounds_for_point(&self, x: i32, y: i32) -> ScreenRect {
        query_monitor_info(x, y)
            .map(|mi| ScreenRect {
                left: mi.rcMonitor.left,
                top: mi.rcMonitor.top,
                right: mi.rcMonitor.right,
                bottom: mi.rcMonitor.bottom,
            })
            .unwrap_or_else(|| self.work_area())
    }

    fn monitor_work_area_for_point(&self, x: i32, y: i32) -> ScreenRect {
        query_monitor_info(x, y)
            .map(|mi| ScreenRect {
                left: mi.rcWork.left,
                top: mi.rcWork.top,
                right: mi.rcWork.right,
                bottom: mi.rcWork.bottom,
            })
            .unwrap_or_else(|| self.work_area())
    }

    fn cursor_pos(&self) -> Option<[i32; 2]> {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                Some([pt.x, pt.y])
            } else {
                None
            }
        }
    }

    fn find_perch_candidate(
        &self,
        pet_screen_x: i32,
        pet_seat_y: i32,
        self_hwnd: isize,
        min_headroom_px: i32,
    ) -> Option<PerchTarget> {
        struct SearchCtx {
            self_hwnd: isize,
            pet_x: i32,
            pet_y: i32,
            min_headroom: i32,
            found: Option<PerchTarget>,
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx) };
            let raw = hwnd.0 as isize;
            if raw == ctx.self_hwnd {
                return BOOL(1);
            }
            if !is_candidate_window(hwnd) {
                return BOOL(1);
            }
            if let Some(rect) = extended_bounds(hwnd) {
                if rect.width() < 160 || rect.height() < 100 {
                    return BOOL(1);
                }
                let mon = query_monitor_info((rect.left + rect.right) / 2, rect.top + 40)
                    .map(|mi| mi.rcWork.top)
                    .unwrap_or(0);
                // Exact headroom matching clamp_pos_with (min_headroom + 6) so landing never jumps down.
                if rect.top < mon + ctx.min_headroom.max(1) + 6 {
                    return BOOL(1);
                }
                let x_inside = ctx.pet_x >= rect.left + 32 && ctx.pet_x <= rect.right - 32;
                let y_near = (ctx.pet_y - rect.top).abs() <= 64;
                if x_inside && y_near {
                    ctx.found = Some(PerchTarget {
                        hwnd_raw: raw,
                        rect,
                    });
                    return BOOL(0);
                }
            }
            BOOL(1)
        }

        let mut ctx = SearchCtx {
            self_hwnd,
            pet_x: pet_screen_x,
            pet_y: pet_seat_y,
            min_headroom: min_headroom_px.max(1),
            found: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut SearchCtx) as isize));
        }
        ctx.found
    }

    fn find_side_perch_candidate(
        &self,
        pet_screen_x: i32,
        pet_mid_y: i32,
        self_hwnd: isize,
        min_side_margin_px: i32,
    ) -> Option<SidePerchTarget> {
        struct SearchCtx {
            self_hwnd: isize,
            pet_x: i32,
            pet_y: i32,
            min_side_margin: i32,
            found: Option<SidePerchTarget>,
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx) };
            let raw = hwnd.0 as isize;
            if raw == ctx.self_hwnd || !is_candidate_window(hwnd) {
                return BOOL(1);
            }
            if let Some(rect) = extended_bounds(hwnd) {
                if rect.width() < 200 || rect.height() < 220 {
                    return BOOL(1);
                }
                if ctx.pet_y < rect.top + 80 || ctx.pet_y > rect.bottom - 80 {
                    return BOOL(1);
                }
                let mi = query_monitor_info((rect.left + rect.right) / 2, ctx.pet_y);
                let (mon_left, mon_right) = mi
                    .map(|m| (m.rcWork.left, m.rcWork.right))
                    .unwrap_or((0, 1920));
                if (ctx.pet_x - rect.left).abs() <= 56
                    && rect.left - mon_left >= ctx.min_side_margin
                {
                    ctx.found = Some(SidePerchTarget {
                        hwnd_raw: raw,
                        rect,
                        side: SideEdge::Left,
                    });
                    return BOOL(0);
                }
                if (ctx.pet_x - rect.right).abs() <= 56
                    && mon_right - rect.right >= ctx.min_side_margin
                {
                    ctx.found = Some(SidePerchTarget {
                        hwnd_raw: raw,
                        rect,
                        side: SideEdge::Right,
                    });
                    return BOOL(0);
                }
            }
            BOOL(1)
        }

        let mut ctx = SearchCtx {
            self_hwnd,
            pet_x: pet_screen_x,
            pet_y: pet_mid_y,
            min_side_margin: min_side_margin_px.max(1),
            found: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut SearchCtx) as isize));
        }
        ctx.found
    }

    fn tracked_window_rect(&self, target_hwnd: isize) -> Option<ScreenRect> {
        if target_hwnd == 0 {
            return None;
        }
        let hwnd = HWND(target_hwnd as *mut c_void);
        if !is_candidate_window(hwnd) {
            return None;
        }
        let rect = extended_bounds(hwnd)?;
        if rect.width() < 80 || rect.height() < 60 {
            return None;
        }
        Some(rect)
    }

    fn foreground_perch_candidate(
        &self,
        self_hwnd: isize,
        min_headroom_px: i32,
    ) -> Option<PerchTarget> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() || (fg.0 as isize) == self_hwnd {
                return None;
            }
            if !is_candidate_window(fg) {
                return None;
            }
            let rect = extended_bounds(fg)?;
            if rect.width() < 220 || rect.height() < 120 {
                return None;
            }
            let mon_top = query_monitor_info((rect.left + rect.right) / 2, rect.top + 40)
                .map(|mi| mi.rcWork.top)
                .unwrap_or(0);
            if rect.top < mon_top + min_headroom_px.max(1) + 6 {
                return None;
            }
            Some(PerchTarget {
                hwnd_raw: fg.0 as isize,
                rect,
            })
        }
    }

    fn discover_idle_play_spots(
        &self,
        anchor_x: i32,
        anchor_y: i32,
        self_hwnd: isize,
        include_windows: bool,
        min_headroom_px: i32,
        min_side_margin_px: i32,
    ) -> Vec<IdlePlaySpot> {
        let (mon_rect, work_rect) = query_monitor_info(anchor_x, anchor_y)
            .map(|mi| {
                (
                    ScreenRect {
                        left: mi.rcMonitor.left,
                        top: mi.rcMonitor.top,
                        right: mi.rcMonitor.right,
                        bottom: mi.rcMonitor.bottom,
                    },
                    ScreenRect {
                        left: mi.rcWork.left,
                        top: mi.rcWork.top,
                        right: mi.rcWork.right,
                        bottom: mi.rcWork.bottom,
                    },
                )
            })
            .unwrap_or_else(|| {
                let wa = self.work_area();
                (wa, wa)
            });

        let mut spots = Vec::new();
        let req_win_top = work_rect.top + min_headroom_px.max(1) + 6;
        let req_side_margin = min_side_margin_px.max(1);

        if include_windows {
            struct WinCtx {
                self_hwnd: isize,
                work: ScreenRect,
                min_top: i32,
                min_side: i32,
                found: Vec<IdlePlaySpot>,
            }
            unsafe extern "system" fn enum_play_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = unsafe { &mut *(lparam.0 as *mut WinCtx) };
                if ctx.found.len() >= 3 {
                    return BOOL(0);
                }
                let raw = hwnd.0 as isize;
                if raw == ctx.self_hwnd || !is_candidate_window(hwnd) {
                    return BOOL(1);
                }
                if let Some(rect) = extended_bounds(hwnd) {
                    if rect.width() < 240 || rect.height() < 120 {
                        return BOOL(1);
                    }
                    let mid_x = (rect.left + rect.right) / 2;
                    let mid_y = (rect.top + rect.bottom) / 2;
                    if mid_x < ctx.work.left
                        || mid_x > ctx.work.right
                        || mid_y < ctx.work.top
                        || mid_y > ctx.work.bottom
                    {
                        return BOOL(1);
                    }
                    let win_top_limit = query_monitor_info(mid_x, rect.top + 40)
                        .map(|mi| mi.rcWork.top + (ctx.min_top - ctx.work.top))
                        .unwrap_or(ctx.min_top);
                    if rect.top < win_top_limit {
                        return BOOL(1);
                    }
                    let seat_x = (rect.left + (rect.width() * 3) / 4)
                        .clamp(ctx.work.left + 72, ctx.work.right - 72);
                    ctx.found.push(IdlePlaySpot {
                        kind: IdlePlaySpotKind::WindowTop(raw),
                        seat_x,
                        seat_y: rect.top,
                    });
                    if rect.width() >= 360 {
                        let win_elem_count = ctx
                            .found
                            .iter()
                            .filter(|s| matches!(s.kind, IdlePlaySpotKind::WindowButtons(_)))
                            .count();
                        if win_elem_count < 2 {
                            ctx.found.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::WindowButtons(raw),
                                seat_x: (rect.right - 92)
                                    .clamp(ctx.work.left + 72, ctx.work.right - 72),
                                seat_y: rect.top,
                            });
                            ctx.found.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::WindowTitle(raw),
                                seat_x: (rect.left + 116)
                                    .clamp(ctx.work.left + 72, ctx.work.right - 72),
                                seat_y: rect.top,
                            });
                        }
                    }
                    if rect.height() >= 260 {
                        let mid_y = (rect.top + rect.bottom) / 2;
                        if rect.left - ctx.work.left >= ctx.min_side {
                            ctx.found.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::WindowSide(raw, SideEdge::Left),
                                seat_x: rect.left,
                                seat_y: mid_y.clamp(
                                    rect.top + 110,
                                    (rect.bottom - 110).max(rect.top + 110),
                                ),
                            });
                        }
                        if ctx.work.right - rect.right >= ctx.min_side {
                            ctx.found.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::WindowSide(raw, SideEdge::Right),
                                seat_x: rect.right,
                                seat_y: mid_y.clamp(
                                    rect.top + 110,
                                    (rect.bottom - 110).max(rect.top + 110),
                                ),
                            });
                        }
                    }
                }
                BOOL(1)
            }

            let mut wctx = WinCtx {
                self_hwnd,
                work: work_rect,
                min_top: req_win_top,
                min_side: req_side_margin,
                found: Vec::new(),
            };
            unsafe {
                let _ = EnumWindows(
                    Some(enum_play_cb),
                    LPARAM((&mut wctx as *mut WinCtx) as isize),
                );
            }
            spots.extend(wctx.found);
        }

        // Read-only Win32 taskbar & shell icon area inspection (never injects input or modifies files)
        unsafe {
            let tray_cls = to_wide("Shell_TrayWnd");
            if let Ok(tray) = FindWindowW(PCWSTR(tray_cls.as_ptr()), PCWSTR::null()) {
                if IsWindowVisible(tray).as_bool() {
                    let start_cls = to_wide("Start");
                    if let Ok(start_hwnd) =
                        FindWindowExW(Some(tray), None, PCWSTR(start_cls.as_ptr()), PCWSTR::null())
                    {
                        let mut sr = RECT::default();
                        if GetWindowRect(start_hwnd, &mut sr).is_ok() {
                            let cx = (sr.left + sr.right) / 2;
                            if cx >= mon_rect.left && cx <= mon_rect.right {
                                spots.push(IdlePlaySpot {
                                    kind: IdlePlaySpotKind::StartButton,
                                    seat_x: cx.clamp(mon_rect.left + 64, mon_rect.right - 64),
                                    seat_y: work_rect.bottom - 4,
                                });
                            }
                        }
                    }

                    let notify_cls = to_wide("TrayNotifyWnd");
                    if let Ok(notify_hwnd) =
                        FindWindowExW(Some(tray), None, PCWSTR(notify_cls.as_ptr()), PCWSTR::null())
                    {
                        let mut nr = RECT::default();
                        if GetWindowRect(notify_hwnd, &mut nr).is_ok()
                            && nr.left >= mon_rect.left
                            && nr.right <= mon_rect.right
                        {
                            spots.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::SystemTray,
                                seat_x: (nr.left - 44).clamp(mon_rect.left + 72, mon_rect.right - 72),
                                seat_y: work_rect.bottom - 4,
                            });
                        }
                    }
                }
            }

            if !spots.iter().any(|s| s.kind == IdlePlaySpotKind::StartButton) {
                spots.push(IdlePlaySpot {
                    kind: IdlePlaySpotKind::StartButton,
                    seat_x: (work_rect.left + 90).clamp(mon_rect.left + 64, mon_rect.right - 64),
                    seat_y: work_rect.bottom - 4,
                });
            }

            // Probe exposed desktop icon grid cells strictly with safe crown headroom above seat_y
            let min_desktop_y = work_rect.top + min_headroom_px.max(220) + 20;
            let mut desktop_added = 0;
            for cx in [work_rect.left + 84, work_rect.left + 178] {
                for step in 0..3 {
                    let cy = min_desktop_y + step * 120;
                    if desktop_added >= 2 || cy > work_rect.bottom - 48 {
                        continue;
                    }
                    let hit = WindowFromPoint(POINT { x: cx, y: cy });
                    if hit.0.is_null() {
                        continue;
                    }
                    let mut cbuf = [0u16; 64];
                    let n = GetClassNameW(hit, &mut cbuf);
                    if n > 0 {
                        let cls = String::from_utf16_lossy(&cbuf[..n as usize]);
                        if matches!(
                            cls.as_str(),
                            "SysListView32" | "SHELLDLL_DefView" | "Progman" | "WorkerW"
                        ) {
                            spots.push(IdlePlaySpot {
                                kind: IdlePlaySpotKind::DesktopIconZone,
                                seat_x: cx,
                                seat_y: cy,
                            });
                            desktop_added += 1;
                        }
                    }
                }
            }
        }

        let ww = work_rect.width().max(300);
        spots.push(IdlePlaySpot {
            kind: IdlePlaySpotKind::TaskbarEdge,
            seat_x: work_rect.left + ww / 3,
            seat_y: work_rect.bottom - 4,
        });
        spots.push(IdlePlaySpot {
            kind: IdlePlaySpotKind::TaskbarEdge,
            seat_x: work_rect.left + (ww * 2) / 3,
            seat_y: work_rect.bottom - 4,
        });

        spots
    }

    fn focus_antigravity(&self) -> FocusResult {
        struct FocusCtx {
            self_pid: u32,
            best_tier: u8,
            best_iconic: bool,
            target: Option<HWND>,
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut FocusCtx) };
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
                    return BOOL(1);
                }
                let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
                    return BOOL(1);
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == ctx.self_pid {
                    return BOOL(1);
                }
            }
            let title = window_title(hwnd).to_ascii_lowercase();
            if title.contains("gemini-chan") {
                return BOOL(1);
            }
            let proc_path = window_process_name(hwnd);
            let proc_base = std::path::Path::new(&proc_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_browser = matches!(
                proc_base.as_str(),
                "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe" | "opera.exe" | "vivaldi.exe"
            );
            let tier = if proc_base == "antigravity.exe" || proc_base.starts_with("antigravity") {
                1u8
            } else if !is_browser && (title == "antigravity" || title.ends_with("- antigravity")) {
                2u8
            } else {
                return BOOL(1);
            };
            let iconic = unsafe { IsIconic(hwnd).as_bool() };
            let better = match ctx.target {
                None => true,
                Some(_) => tier < ctx.best_tier || (tier == ctx.best_tier && ctx.best_iconic && !iconic),
            };
            if better {
                ctx.best_tier = tier;
                ctx.best_iconic = iconic;
                ctx.target = Some(hwnd);
            }
            BOOL(1)
        }

        let self_pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let mut ctx = FocusCtx {
            self_pid,
            best_tier: u8::MAX,
            best_iconic: true,
            target: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut FocusCtx) as isize));
            if let Some(hwnd) = ctx.target {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                if SetForegroundWindow(hwnd).as_bool() {
                    return FocusResult::Focused;
                }
                return FocusResult::FoundButDenied;
            }
        }
        FocusResult::NotFound
    }

    fn is_primary_mouse_down(&self) -> bool {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetAsyncKeyState(vkey: i32) -> i16;
        }
        unsafe {
            let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                0x02
            } else {
                0x01
            };
            (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PerchZAction {
    KeepCurrent,
    PromoteTopmost,
    PlaceBehind {
        anchor: isize,
        anchor_topmost: bool,
    },
}

fn decide_perch_z_action(
    self_topmost: bool,
    self_above_target: bool,
    self_below_pet_cover: bool,
    pet_cover: Option<(isize, bool)>,
) -> PerchZAction {
    match pet_cover {
        None => {
            if self_topmost && self_above_target {
                PerchZAction::KeepCurrent
            } else {
                PerchZAction::PromoteTopmost
            }
        }
        Some((anchor, anchor_topmost)) => {
            if self_above_target && self_below_pet_cover && self_topmost == anchor_topmost {
                PerchZAction::KeepCurrent
            } else {
                PerchZAction::PlaceBehind {
                    anchor,
                    anchor_topmost,
                }
            }
        }
    }
}

fn inflate_rect(r: ScreenRect, pad: i32) -> ScreenRect {
    ScreenRect {
        left: r.left - pad,
        top: r.top - pad,
        right: r.right + pad,
        bottom: r.bottom + pad,
    }
}

unsafe fn is_topmost_hwnd(hwnd: HWND) -> bool {
    unsafe { (GetWindowLongW(hwnd, GWL_EXSTYLE) & (WS_EX_TOPMOST.0 as i32)) != 0 }
}

unsafe fn is_owned_by_target(hwnd: HWND, target: HWND) -> bool {
    unsafe {
        matches!(GetWindow(hwnd, GW_OWNER), Ok(owner) if owner == target)
            || (hwnd != target && GetAncestor(hwnd, GA_ROOTOWNER) == target)
    }
}

unsafe fn is_window_above(upper: HWND, lower: HWND) -> bool {
    unsafe {
        let mut cur = lower;
        for _ in 0..2048 {
            let Ok(prev) = GetWindow(cur, GW_HWNDPREV) else {
                return false;
            };
            if prev.0.is_null() || prev == cur {
                return false;
            }
            if prev == upper {
                return true;
            }
            cur = prev;
        }
        false
    }
}

unsafe fn try_place_behind(
    self_h: HWND,
    anchor: HWND,
    anchor_topmost: bool,
    target_h: HWND,
) -> bool {
    unsafe {
        let self_top = is_topmost_hwnd(self_h);
        if self_top && !anchor_topmost {
            let _ = SetWindowPos(
                self_h,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        } else if !self_top && anchor_topmost {
            let _ = SetWindowPos(
                self_h,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let res = SetWindowPos(
            self_h,
            Some(anchor),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        res.is_ok() && is_window_above(self_h, target_h)
    }
}

fn rects_overlap(a: ScreenRect, b: ScreenRect) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

pub(crate) fn rect_contains(outer: ScreenRect, inner: ScreenRect) -> bool {
    outer.left <= inner.left
        && outer.right >= inner.right
        && outer.top <= inner.top
        && outer.bottom >= inner.bottom
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn query_monitor_info(x: i32, y: i32) -> Option<MONITORINFO> {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some(mi)
        } else {
            None
        }
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        cloaked != 0
    }
}

fn is_candidate_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return false;
        }
        if is_cloaked(hwnd) {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let is_layered = (ex & (WS_EX_LAYERED.0 as i32)) != 0;
        let is_transparent = (ex & (WS_EX_TRANSPARENT.0 as i32)) != 0;
        if is_layered && is_transparent {
            return false;
        }
        if is_layered {
            let mut alpha: u8 = 255;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha == 0
            {
                return false;
            }
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return false;
        }
        let title = window_title(hwnd);
        if title == "Program Manager" || title == "Windows Input Experience" {
            return false;
        }
        true
    }
}

fn extended_bounds(hwnd: HWND) -> Option<ScreenRect> {
    unsafe {
        let mut rect = RECT::default();
        let res = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        );
        if res.is_ok() {
            Some(ScreenRect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            })
        } else {
            None
        }
    }
}

fn window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn window_process_name(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_handle,
            Default::default(),
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = windows::Win32::Foundation::CloseHandle(proc_handle);
        if ok.is_ok() {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_handles_full_and_partial_cover() {
        let pet = ScreenRect {
            left: 100,
            top: 200,
            right: 260,
            bottom: 420,
        };
        let full = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let exact = pet;
        let partial = ScreenRect {
            left: 110,
            top: 200,
            right: 500,
            bottom: 600,
        };
        assert!(rect_contains(full, pet));
        assert!(rect_contains(exact, pet));
        assert!(!rect_contains(partial, pet));
    }

    #[test]
    fn perch_z_action_keeps_pet_above_target_and_yields_to_pet_cover() {
        assert_eq!(
            decide_perch_z_action(false, false, false, None),
            PerchZAction::PromoteTopmost
        );
        assert_eq!(
            decide_perch_z_action(true, false, false, None),
            PerchZAction::PromoteTopmost
        );
        assert_eq!(
            decide_perch_z_action(true, true, true, None),
            PerchZAction::KeepCurrent
        );
        assert_eq!(
            decide_perch_z_action(false, true, true, Some((123, false))),
            PerchZAction::KeepCurrent
        );
        assert_eq!(
            decide_perch_z_action(false, false, false, Some((123, false))),
            PerchZAction::PlaceBehind {
                anchor: 123,
                anchor_topmost: false
            }
        );
        assert_eq!(
            decide_perch_z_action(true, true, false, Some((123, false))),
            PerchZAction::PlaceBehind {
                anchor: 123,
                anchor_topmost: false
            }
        );

        let padded = inflate_rect(
            ScreenRect {
                left: 100,
                top: 200,
                right: 260,
                bottom: 420,
            },
            12,
        );
        assert_eq!(
            padded,
            ScreenRect {
                left: 88,
                top: 188,
                right: 272,
                bottom: 432
            }
        );
    }
}
