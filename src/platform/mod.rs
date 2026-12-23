#[cfg(windows)]
pub mod windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PerchTarget {
    pub hwnd_raw: isize,
    pub rect: ScreenRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub struct SidePerchTarget {
    pub hwnd_raw: isize,
    pub rect: ScreenRect,
    pub side: SideEdge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdlePlaySpotKind {
    WindowTop(isize),
    WindowSide(isize, SideEdge),
    WindowButtons(isize),
    WindowTitle(isize),
    StartButton,
    SystemTray,
    DesktopIconZone,
    TaskbarEdge,
}

#[derive(Debug, Clone, Copy)]
pub struct IdlePlaySpot {
    pub kind: IdlePlaySpotKind,
    pub seat_x: i32,
    pub seat_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusResult {
    Focused,
    FoundButDenied,
    NotFound,
}

pub trait DesktopPlatform {
    fn apply_overlay_styles(&self, self_hwnd: isize);
    fn set_always_on_top(&self, self_hwnd: isize, on_top: bool);
    fn sync_perch_z_order(&self, self_hwnd: isize, target_hwnd: isize, pet_bounds: ScreenRect) -> bool;
    fn work_area(&self) -> ScreenRect;
    fn monitor_bounds_for_point(&self, x: i32, y: i32) -> ScreenRect;
    fn monitor_work_area_for_point(&self, x: i32, y: i32) -> ScreenRect;
    fn cursor_pos(&self) -> Option<[i32; 2]>;
    fn find_perch_candidate(
        &self,
        pet_screen_x: i32,
        pet_seat_y: i32,
        self_hwnd: isize,
        min_headroom_px: i32,
    ) -> Option<PerchTarget>;
    fn find_side_perch_candidate(
        &self,
        pet_screen_x: i32,
        pet_mid_y: i32,
        self_hwnd: isize,
        min_side_margin_px: i32,
    ) -> Option<SidePerchTarget>;
    fn tracked_window_rect(&self, target_hwnd: isize) -> Option<ScreenRect>;
    fn foreground_perch_candidate(&self, self_hwnd: isize, min_headroom_px: i32)
        -> Option<PerchTarget>;
    fn discover_idle_play_spots(
        &self,
        anchor_x: i32,
        anchor_y: i32,
        self_hwnd: isize,
        include_windows: bool,
        min_headroom_px: i32,
        min_side_margin_px: i32,
    ) -> Vec<IdlePlaySpot>;
    fn focus_antigravity(&self) -> FocusResult;
    fn is_primary_mouse_down(&self) -> bool {
        true
    }
}

#[cfg(windows)]
pub fn default_platform() -> Box<dyn DesktopPlatform> {
    Box::new(windows::WindowsPlatform)
}
