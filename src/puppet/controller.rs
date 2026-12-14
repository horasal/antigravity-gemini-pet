use crate::puppet::spring::SecondOrderSpring;
use crate::puppet::{DrawQuad, PET_ANCHOR_X, PET_SEAT_Y, PetHitZone, PuppetAssets};
use crate::rig_schema::{BoneParent, BonesConfig, PartSpec};
use crate::state::{Expression, PetActivity, PetPosture};
use std::collections::HashMap;
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkVariant {
    #[default]
    OrbitFocus,
    HologramPad,
    InspectCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MotionStyle {
    #[default]
    None,
    Walk {
        dir: f32,
    },
    PushHud {
        push_side: f32,
        move_dir: f32,
    },
    PullHud {
        hud_side: f32,
        move_dir: f32,
    },
    WorkAction {
        variant: WorkVariant,
    },
    PlayIcon,
    PlayStartMenu,
    PlayTray,
    PlayDangle,
    PlayWindowButtons,
    PlayWindowTitle,
    PlayTeaBreak,
    TinkerHud {
        hud_side: f32,
        intense: bool,
    },
    WindowDropStartled,
    WindowDropGlide {
        drift_dir: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleKind {
    Heart,
    Star,
    Zzz,
}

#[derive(Debug, Clone)]
pub struct Particle {
    pub kind: ParticleKind,
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub age: f32,
    pub lifetime: f32,
    pub size: f32,
}

pub struct PuppetController {
    time: f32,
    breath_phase: f32,
    breath_speed: f32,
    tail_phase: f32,
    tail_speed: f32,
    gait_phase: f32,
    gait_speed: f32,
    orbit_phase: f32,
    orbit_speed: f32,
    hop_x_smooth: f32,
    hop_y_smooth: f32,
    work_lean_smooth: f32,
    bounce_cooldown: f32,
    active_prop: Option<&'static str>,
    prop_alpha: f32,
    blink_timer: f32,
    blink_duration: f32,
    ear_flick_timer: f32,
    ear_flick_side: i8,
    ear_flick_dur: f32,
    part_springs: HashMap<String, SecondOrderSpring>,
    squash_spring: SecondOrderSpring,
    drag_swing_spring: SecondOrderSpring,
    look_x: SecondOrderSpring,
    look_y: SecondOrderSpring,
    pub particles: Vec<Particle>,
    sleep_zzz_accum: f32,
    work_star_accum: f32,
    last_quads: Vec<DrawQuad>,
}

impl PuppetController {
    pub fn new(assets: &PuppetAssets) -> Self {
        let mut part_springs = HashMap::new();
        for part in assets.all_spring_specs() {
            if let Some(sp) = &part.spring {
                part_springs.insert(
                    part.id.clone(),
                    SecondOrderSpring::new(sp.freq, sp.damping, sp.response, 0.0),
                );
            }
        }
        Self {
            time: 0.0,
            breath_phase: 0.0,
            breath_speed: 2.4,
            tail_phase: 0.0,
            tail_speed: 2.1,
            gait_phase: 0.0,
            gait_speed: 2.4,
            orbit_phase: 0.0,
            orbit_speed: 1.8,
            hop_x_smooth: 0.0,
            hop_y_smooth: 0.0,
            work_lean_smooth: 0.0,
            bounce_cooldown: 0.0,
            active_prop: None,
            prop_alpha: 0.0,
            blink_timer: 3.2,
            blink_duration: 0.0,
            ear_flick_timer: 2.6,
            ear_flick_side: 1,
            ear_flick_dur: 0.0,
            part_springs,
            squash_spring: SecondOrderSpring::new(3.4, 0.42, 1.1, 1.0),
            drag_swing_spring: SecondOrderSpring::new(2.2, 0.32, 0.85, 0.0),
            look_x: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            look_y: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            particles: Vec::new(),
            sleep_zzz_accum: 0.0,
            work_star_accum: 0.0,
            last_quads: Vec::new(),
        }
    }

    pub fn trigger_bounce(&mut self, vel: f32) {
        self.squash_spring.impulse(vel);
        for (id, s) in &mut self.part_springs {
            let dir = if id.contains("left") { -1.0 } else { 1.0 };
            s.impulse(vel * 38.0 * dir);
        }
    }

    pub fn trigger_soft_bounce(&mut self, vel: f32) {
        if self.bounce_cooldown > 0.0 {
            return;
        }
        self.bounce_cooldown = 0.55;
        self.trigger_bounce(vel);
    }

    pub fn trigger_headpat(&mut self) {
        self.squash_spring.impulse(-1.4);
        for (id, s) in &mut self.part_springs {
            if id.contains("ear") || id == "ahoge" || id == "tail" || id.contains("hair_lock") {
                s.impulse(64.0);
            } else if id.contains("hat") {
                s.impulse(18.0);
            } else if id.contains("cape") || id.contains("cloak") {
                s.impulse(22.0);
            }
        }
        for i in 0..4 {
            let spread = (i as f32 - 1.5) * 16.0;
            self.particles.push(Particle {
                kind: ParticleKind::Heart,
                pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 155.0 - (i as f32 * 6.0)],
                vel: [spread * 0.4, -34.0 - (i as f32 * 5.0)],
                age: 0.0,
                lifetime: 1.25,
                size: 13.0,
            });
        }
    }

    pub fn trigger_tail_poke(&mut self) {
        self.squash_spring.impulse(2.0);
        if let Some(t) = self.part_springs.get_mut("tail") {
            t.impulse(145.0);
        }
        for (id, s) in &mut self.part_springs {
            if id.contains("cape") || id.contains("cloak") {
                s.impulse(95.0);
            } else if id.contains("hat") {
                s.impulse(22.0);
            } else if id.contains("ear") || id == "ahoge" {
                s.impulse(80.0);
            }
        }
    }

    pub fn trigger_drag_velocity(&mut self, vx: f32) {
        let target_deg = (-vx * 0.025).clamp(-26.0, 26.0);
        self.drag_swing_spring.impulse(target_deg * 0.8);
    }

    pub fn trigger_startled_burst(&mut self) {
        self.squash_spring.impulse(2.6);
        for (id, s) in &mut self.part_springs {
            let dir = if id.contains("left") { -1.0 } else { 1.0 };
            s.impulse(120.0 * dir);
        }
        for i in 0..5 {
            let angle = (i as f32 - 2.0) * 0.55;
            self.particles.push(Particle {
                kind: ParticleKind::Star,
                pos: [PET_ANCHOR_X + angle * 24.0, PET_SEAT_Y - 140.0],
                vel: [angle * 42.0, -48.0 + (i as f32 * 6.0)],
                age: 0.0,
                lifetime: 1.05,
                size: 13.0,
            });
        }
    }

    pub fn trigger_perch_sparkle(&mut self) {
        for i in 0..3 {
            let spread = (i as f32 - 1.0) * 26.0;
            self.particles.push(Particle {
                kind: ParticleKind::Star,
                pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 12.0],
                vel: [spread * 0.35, -30.0],
                age: 0.0,
                lifetime: 0.85,
                size: 11.0,
            });
        }
    }

    pub fn has_active_impulse(&self) -> bool {
        self.blink_duration > 0.0
            || self.ear_flick_dur > 0.0
            || (self.squash_spring.value() - 1.0).abs() > 0.015
            || self.squash_spring.velocity().abs() > 0.12
            || self.drag_swing_spring.value().abs() > 0.8
            || self.drag_swing_spring.velocity().abs() > 2.5
            || self.look_x.velocity().abs() > 0.35
            || self.look_y.velocity().abs() > 0.35
            || (self.prop_alpha > 0.01 && self.prop_alpha < 0.99)
            || self.hop_x_smooth.abs() > 0.25
            || self.hop_y_smooth.abs() > 0.25
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        posture: PetPosture,
        activity: PetActivity,
        expression: Expression,
        motion: MotionStyle,
        cursor_rel: [f32; 2],
        drag_vx: f32,
        assets: &PuppetAssets,
        pet_scale: f32,
    ) {
        let dt = dt.clamp(0.001, 0.15);
        self.time += dt;
        self.bounce_cooldown = (self.bounce_cooldown - dt).max(0.0);

        // Smooth frequency targets + continuous phase accumulation prevent hook transition snaps
        let target_breath_speed = match (activity, motion) {
            (PetActivity::Sleeping, _) => 1.5,
            (_, MotionStyle::WindowDropStartled) => 5.0,
            (PetActivity::Working, _) => 3.2,
            _ => 2.4,
        };
        let target_tail_speed = match motion {
            MotionStyle::WindowDropStartled => 20.0,
            MotionStyle::WindowDropGlide { .. } => 12.0,
            MotionStyle::Walk { .. } => 8.0,
            MotionStyle::PushHud { .. } | MotionStyle::PullHud { .. } => 7.2,
            MotionStyle::PlayStartMenu | MotionStyle::PlayTray => 6.2,
            MotionStyle::TinkerHud { intense: true, .. } => 7.5,
            MotionStyle::TinkerHud { intense: false, .. } => 4.2,
            MotionStyle::PlayWindowButtons | MotionStyle::PlayWindowTitle => 4.8,
            MotionStyle::PlayTeaBreak => 1.9,
            MotionStyle::WorkAction { .. } => 4.6,
            _ => match activity {
                PetActivity::Happy | PetActivity::Working => 5.2,
                PetActivity::Playing => 4.4,
                PetActivity::ErrorShock => 10.5,
                PetActivity::Strolling => 5.5,
                PetActivity::Sleeping => 1.3,
                PetActivity::Idle => 2.1,
            },
        };
        let target_gait_speed = match motion {
            MotionStyle::WindowDropStartled => 28.0,
            MotionStyle::WindowDropGlide { .. } => 14.0,
            MotionStyle::Walk { .. } => 10.5,
            MotionStyle::PushHud { .. } | MotionStyle::PullHud { .. } => 7.2,
            MotionStyle::PlayStartMenu => 8.5,
            MotionStyle::PlayTray => 6.0,
            MotionStyle::PlayDangle => 5.6,
            MotionStyle::TinkerHud { intense: true, .. } => 9.5,
            MotionStyle::TinkerHud { intense: false, .. } => 5.6,
            MotionStyle::PlayWindowButtons => 5.2,
            MotionStyle::PlayWindowTitle => 4.4,
            MotionStyle::PlayTeaBreak => 1.8,
            MotionStyle::WorkAction { .. } => 4.8,
            _ => match activity {
                PetActivity::Happy => 6.2,
                PetActivity::Working => 4.5,
                PetActivity::Playing => 4.6,
                PetActivity::Strolling => 9.0,
                _ => 2.4,
            },
        };
        let target_orbit_speed = match (motion, activity) {
            (MotionStyle::WindowDropGlide { .. }, _) => 4.0,
            (MotionStyle::TinkerHud { .. }, _) => 3.6,
            (MotionStyle::WorkAction { .. }, _) => 3.2,
            (_, PetActivity::Working) => 3.2,
            _ => 1.8,
        };
        let s_alpha = 1.0 - (-dt * 6.5).exp();
        self.breath_speed += (target_breath_speed - self.breath_speed) * s_alpha;
        self.tail_speed += (target_tail_speed - self.tail_speed) * s_alpha;
        self.gait_speed += (target_gait_speed - self.gait_speed) * s_alpha;
        self.orbit_speed += (target_orbit_speed - self.orbit_speed) * s_alpha;

        let wrap = TAU * 100.0;
        self.breath_phase = (self.breath_phase + dt * self.breath_speed) % wrap;
        self.tail_phase = (self.tail_phase + dt * self.tail_speed) % wrap;
        self.gait_phase = (self.gait_phase + dt * self.gait_speed) % wrap;
        self.orbit_phase = (self.orbit_phase + dt * self.orbit_speed) % wrap;

        let (target_hop_x, target_hop_y) = match motion {
            MotionStyle::Walk { dir } => (
                dir * self.gait_phase.cos() * 2.0,
                -self.gait_phase.sin().abs() * 6.0,
            ),
            MotionStyle::PushHud { push_side, .. } => (
                push_side * (5.5 + self.gait_phase.sin().max(0.0) * 3.5),
                -self.gait_phase.sin().abs() * 3.0,
            ),
            MotionStyle::PullHud { move_dir, .. } => (
                move_dir * (4.0 + self.gait_phase.sin().max(0.0) * 3.0),
                -self.gait_phase.sin().abs() * 4.5,
            ),
            MotionStyle::PlayStartMenu => (0.0, -self.gait_phase.sin().abs() * 8.0),
            MotionStyle::PlayTray => (self.gait_phase.sin() * 4.0, 0.0),
            MotionStyle::PlayWindowButtons => ((self.gait_phase * 0.5).sin() * 2.5, -1.5),
            MotionStyle::PlayWindowTitle => (0.0, -self.gait_phase.sin().abs() * 2.2),
            MotionStyle::PlayTeaBreak => (0.0, (self.breath_phase * 0.5).sin() * 0.8),
            MotionStyle::TinkerHud { hud_side, .. } => {
                (hud_side * 6.0, -self.gait_phase.sin().max(0.0) * 2.5)
            }
            MotionStyle::WindowDropStartled => (self.gait_phase.sin() * 2.2, -3.0),
            MotionStyle::WindowDropGlide { drift_dir } => (
                drift_dir * 3.0 + self.gait_phase.sin() * 6.5,
                (self.gait_phase * 1.2).sin() * 2.5,
            ),
            _ if activity == PetActivity::Strolling => (0.0, -self.gait_phase.sin().abs() * 5.0),
            _ => (0.0, 0.0),
        };
        let hop_alpha = 1.0 - (-dt * 12.0).exp();
        self.hop_x_smooth += (target_hop_x - self.hop_x_smooth) * hop_alpha;
        self.hop_y_smooth += (target_hop_y - self.hop_y_smooth) * hop_alpha;

        let target_lean = if activity == PetActivity::Working {
            1.0
        } else {
            0.0
        };
        let lean_alpha = 1.0 - (-dt * 8.0).exp();
        self.work_lean_smooth += (target_lean - self.work_lean_smooth) * lean_alpha;

        let desired_prop: Option<&'static str> = match motion {
            MotionStyle::TinkerHud { .. } => Some("wrench"),
            MotionStyle::WorkAction {
                variant: WorkVariant::HologramPad,
            } => Some("quill_pad"),
            MotionStyle::WorkAction {
                variant: WorkVariant::InspectCode,
            }
            | MotionStyle::PlayWindowButtons => Some("magnifier"),
            MotionStyle::PlayTeaBreak => Some("teacup"),
            _ => None,
        };
        if self.active_prop == desired_prop {
            if self.active_prop.is_some() {
                self.prop_alpha = (self.prop_alpha + dt * 4.5).min(1.0);
            } else {
                self.prop_alpha = 0.0;
            }
        } else if self.prop_alpha > 0.01 {
            self.prop_alpha = (self.prop_alpha - dt * 5.5).max(0.0);
            if self.prop_alpha <= 0.01 {
                self.prop_alpha = 0.0;
                self.active_prop = desired_prop;
            }
        } else {
            self.prop_alpha = 0.0;
            self.active_prop = desired_prop;
        }

        // Natural blink
        if activity != PetActivity::Sleeping {
            if self.blink_duration > 0.0 {
                self.blink_duration -= dt;
            } else {
                self.blink_timer -= dt;
                if self.blink_timer <= 0.0 {
                    self.blink_duration = 0.13;
                    self.blink_timer = 3.5 + (self.time.sin().abs() * 2.5);
                }
            }
        }

        // Cat-like asynchronous single-ear flick
        if activity != PetActivity::Sleeping {
            if self.ear_flick_dur > 0.0 {
                self.ear_flick_dur -= dt;
            } else {
                self.ear_flick_timer -= dt;
                if self.ear_flick_timer <= 0.0 {
                    self.ear_flick_dur = 0.22;
                    self.ear_flick_side = -self.ear_flick_side;
                    self.ear_flick_timer = 2.6 + (self.time * 1.7).cos().abs() * 3.0;
                    let ear_id = if self.ear_flick_side > 0 {
                        "ear_right"
                    } else {
                        "ear_left"
                    };
                    if let Some(sp) = self.part_springs.get_mut(ear_id) {
                        sp.impulse(if self.ear_flick_side > 0 { 72.0 } else { -72.0 });
                    }
                }
            }
        }

        let lx_target = (cursor_rel[0] / 360.0).clamp(-1.0, 1.0);
        let ly_target = (cursor_rel[1] / 360.0).clamp(-1.0, 1.0);
        self.look_x.update(dt, lx_target);
        self.look_y.update(dt, ly_target);

        let squash_y = self.squash_spring.update(dt, 1.0).clamp(0.80, 1.22);
        let squash_x = (2.0 - squash_y).clamp(0.82, 1.22);

        let drag_target = if posture == PetPosture::Dragged {
            (-drag_vx * 0.022).clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let drag_angle = self.drag_swing_spring.update(dt, drag_target);

        let tail_sin = self.tail_phase.sin();
        let tail_harm = (self.tail_phase * 2.0).sin();
        let gait_sin = self.gait_phase.sin();
        let breath_sin = self.breath_phase.sin();

        let all_specs: Vec<&PartSpec> = assets.all_spring_specs();
        for part in all_specs {
            if let Some(spring) = self.part_springs.get_mut(&part.id) {
                let role = part.anim_role.as_deref().unwrap_or("");
                let ambient = match role {
                    "tail" => {
                        let base_wave = tail_sin * 9.5 + tail_harm * 3.5;
                        match motion {
                            MotionStyle::WindowDropStartled => 28.0 + gait_sin * 4.0,
                            MotionStyle::WindowDropGlide { drift_dir } => {
                                -drift_dir * 14.0 + 18.0 + tail_sin * 11.0
                            }
                            MotionStyle::PushHud { push_side, .. } => {
                                -push_side * 12.0 + tail_sin * 12.0
                            }
                            MotionStyle::PullHud { move_dir, .. } => {
                                -move_dir * 16.0 + tail_sin * 11.0
                            }
                            MotionStyle::TinkerHud {
                                hud_side,
                                intense: true,
                            } => -hud_side * 10.0 + tail_sin * 15.0,
                            MotionStyle::TinkerHud { .. }
                            | MotionStyle::WorkAction { .. }
                            | MotionStyle::PlayWindowButtons
                            | MotionStyle::PlayWindowTitle => tail_sin * 12.0 + tail_harm * 4.0,
                            MotionStyle::PlayTeaBreak => tail_sin * 6.5,
                            MotionStyle::Walk { .. } => tail_sin * 16.0,
                            MotionStyle::PlayStartMenu | MotionStyle::PlayTray => tail_sin * 17.0,
                            _ => match activity {
                                PetActivity::Happy | PetActivity::Working => {
                                    base_wave + tail_sin * 5.0
                                }
                                PetActivity::Playing => base_wave + tail_sin * 6.5,
                                PetActivity::ErrorShock => 20.0 + tail_sin * 5.0,
                                PetActivity::Strolling => tail_sin * 14.0,
                                _ => base_wave,
                            },
                        }
                    }
                    "ahoge" => {
                        let mut a = (breath_sin * 6.5) + self.look_x.value() * 6.0;
                        a += match motion {
                            MotionStyle::WindowDropStartled => 20.0,
                            MotionStyle::WindowDropGlide { .. } => gait_sin * 18.0,
                            MotionStyle::PushHud { push_side, .. } => push_side * 7.0 + gait_sin * 6.0,
                            MotionStyle::PullHud { move_dir, .. } => move_dir * 6.0 + gait_sin * 7.0,
                            MotionStyle::Walk { .. } => gait_sin * 9.0,
                            MotionStyle::TinkerHud { intense: true, .. } => gait_sin * 11.0,
                            MotionStyle::PlayIcon
                            | MotionStyle::PlayStartMenu
                            | MotionStyle::PlayWindowTitle => gait_sin * 10.0,
                            _ if matches!(activity, PetActivity::Happy | PetActivity::Playing) => {
                                gait_sin * 7.0
                            }
                            _ => 0.0,
                        };
                        a
                    }
                    "ear_left" => match motion {
                        MotionStyle::WindowDropStartled => -24.0,
                        MotionStyle::WindowDropGlide { .. } => -15.0 + gait_sin * 6.0,
                        MotionStyle::PlayIcon => -6.0 + gait_sin * 9.0,
                        MotionStyle::PlayStartMenu => 6.0 + gait_sin * 7.0,
                        MotionStyle::PlayTray => gait_sin * 10.0,
                        MotionStyle::PlayWindowButtons => -5.0 + gait_sin * 4.0,
                        MotionStyle::PlayWindowTitle => 5.0 + gait_sin * 6.0,
                        MotionStyle::PlayTeaBreak => (breath_sin * 3.0) - 2.0,
                        MotionStyle::PushHud { push_side, .. } => push_side * 5.0 - 4.0,
                        MotionStyle::PullHud { move_dir, .. } => move_dir * 4.0 - 3.0,
                        MotionStyle::TinkerHud { hud_side, .. } => hud_side * 4.0 + gait_sin * 5.0,
                        _ => {
                            let base = (breath_sin * 2.5) + self.look_x.value() * 5.5;
                            match activity {
                                PetActivity::ErrorShock => -20.0,
                                PetActivity::Happy => 8.0 + gait_sin * 4.0,
                                PetActivity::Playing => gait_sin * 7.0,
                                _ => base,
                            }
                        }
                    },
                    "ear_right" => match motion {
                        MotionStyle::WindowDropStartled => 24.0,
                        MotionStyle::WindowDropGlide { .. } => 15.0 - gait_sin * 6.0,
                        MotionStyle::PlayIcon => 6.0 - gait_sin * 9.0,
                        MotionStyle::PlayStartMenu => -6.0 - gait_sin * 7.0,
                        MotionStyle::PlayTray => (self.gait_phase + 0.8).sin() * 10.0,
                        MotionStyle::PlayWindowButtons => 5.0 - gait_sin * 4.0,
                        MotionStyle::PlayWindowTitle => -5.0 - gait_sin * 6.0,
                        MotionStyle::PlayTeaBreak => -(breath_sin * 3.0) + 2.0,
                        MotionStyle::PushHud { push_side, .. } => push_side * 5.0 + 4.0,
                        MotionStyle::PullHud { move_dir, .. } => move_dir * 4.0 + 3.0,
                        MotionStyle::TinkerHud { hud_side, .. } => hud_side * 4.0 - gait_sin * 5.0,
                        _ => {
                            let base = -(breath_sin * 2.5) + self.look_x.value() * 5.5;
                            match activity {
                                PetActivity::ErrorShock => 20.0,
                                PetActivity::Happy => -8.0 - gait_sin * 4.0,
                                PetActivity::Playing => -gait_sin * 7.0,
                                _ => base,
                            }
                        }
                    },
                    "clip" => (self.breath_phase + 0.8).sin() * 4.0 + self.look_x.value() * 3.5,
                    "hat" => {
                        let base = breath_sin * 0.45;
                        let adj = match motion {
                            MotionStyle::WindowDropStartled => -5.5,
                            MotionStyle::WindowDropGlide { drift_dir } => -drift_dir * 3.0,
                            MotionStyle::Walk { dir } => -dir * 1.2 + gait_sin * 0.8,
                            MotionStyle::TinkerHud { hud_side, .. } => -hud_side * 1.2,
                            MotionStyle::PlayTeaBreak => breath_sin * 0.6,
                            _ if activity == PetActivity::ErrorShock => -4.5,
                            _ => 0.0,
                        };
                        (base + adj).clamp(-7.0, 7.0)
                    }
                    "cape" => {
                        let base_wave = tail_sin * 7.5 + tail_harm * 2.5 + breath_sin * 1.5;
                        match motion {
                            MotionStyle::WindowDropStartled => 18.0 + gait_sin * 3.0,
                            MotionStyle::WindowDropGlide { drift_dir } => {
                                -drift_dir * 14.0 + tail_sin * 8.0
                            }
                            MotionStyle::PushHud { push_side, .. } => {
                                -push_side * 10.0 + tail_sin * 9.0
                            }
                            MotionStyle::PullHud { move_dir, .. } => {
                                -move_dir * 13.0 + tail_sin * 9.0
                            }
                            MotionStyle::Walk { dir } => -dir * 12.0 + tail_sin * 8.0,
                            MotionStyle::TinkerHud { .. }
                            | MotionStyle::WorkAction { .. }
                            | MotionStyle::PlayWindowButtons
                            | MotionStyle::PlayWindowTitle => tail_sin * 8.5 + tail_harm * 2.0,
                            MotionStyle::PlayTeaBreak => breath_sin * 3.5,
                            _ => match activity {
                                PetActivity::ErrorShock => 16.0 + tail_sin * 4.0,
                                PetActivity::Strolling => tail_sin * 10.0,
                                _ => base_wave,
                            },
                        }
                    }
                    "hair_lock_left" => match motion {
                        MotionStyle::WindowDropGlide { .. } | MotionStyle::WindowDropStartled => {
                            24.0 + gait_sin * 8.0
                        }
                        MotionStyle::Walk { dir } => -dir * 6.0 + gait_sin * 5.5,
                        _ => (self.breath_phase + 0.4).sin() * 4.5 - self.look_x.value() * 4.0,
                    },
                    "hair_lock_right" => match motion {
                        MotionStyle::WindowDropGlide { .. } | MotionStyle::WindowDropStartled => {
                            -24.0 - gait_sin * 8.0
                        }
                        MotionStyle::Walk { dir } => -dir * 6.0 - gait_sin * 5.5,
                        _ => -(self.breath_phase + 0.4).sin() * 4.5 - self.look_x.value() * 4.0,
                    },
                    "hair_back" => match motion {
                        MotionStyle::WindowDropGlide { .. } => gait_sin * 12.0,
                        MotionStyle::Walk { dir } => -dir * 5.0 + gait_sin * 4.0,
                        _ => -self.look_x.value() * 4.0 + breath_sin * 2.5,
                    },
                    "head" => match motion {
                        MotionStyle::PushHud { push_side, .. } => push_side * 9.0 + gait_sin * 2.5,
                        MotionStyle::PullHud { move_dir, .. } => move_dir * 8.5 + gait_sin * 2.5,
                        MotionStyle::TinkerHud { hud_side, .. } => hud_side * 10.0 + gait_sin * 3.5,
                        MotionStyle::Walk { dir } => dir * 4.0 + gait_sin * 2.5,
                        MotionStyle::PlayIcon => (self.gait_phase * 0.5).sin() * 12.0,
                        MotionStyle::PlayTray => (self.gait_phase * 0.6).sin() * 9.0,
                        MotionStyle::PlayWindowButtons => -7.0 + (self.gait_phase * 0.5).sin() * 4.0,
                        MotionStyle::PlayWindowTitle => 8.0 + (self.gait_phase * 0.6).sin() * 5.0,
                        MotionStyle::PlayTeaBreak => 5.0 + breath_sin * 3.0,
                        MotionStyle::WorkAction {
                            variant: WorkVariant::HologramPad,
                        } => self.look_x.value() * 4.0 + 4.5 + gait_sin * 2.0,
                        MotionStyle::WorkAction {
                            variant: WorkVariant::InspectCode,
                        } => -6.5 + self.look_x.value() * 4.0 + gait_sin * 2.5,
                        MotionStyle::WorkAction {
                            variant: WorkVariant::OrbitFocus,
                        } => self.look_x.value() * 5.5 + gait_sin * 2.5,
                        MotionStyle::WindowDropStartled => gait_sin * 3.5,
                        MotionStyle::WindowDropGlide { drift_dir } => {
                            -drift_dir * 7.0 + (self.gait_phase * 0.5).sin() * 4.0
                        }
                        _ => {
                            let tilt = self.look_x.value() * 5.5;
                            if activity == PetActivity::Working {
                                tilt + gait_sin * 2.2
                            } else if activity == PetActivity::Playing {
                                tilt + (self.gait_phase * 0.5).sin() * 7.5
                            } else {
                                tilt
                            }
                        }
                    },
                    "arm_left" => match motion {
                        MotionStyle::PushHud { push_side, .. } => {
                            -push_side * 38.0 + gait_sin * 7.0
                        }
                        MotionStyle::PullHud { hud_side, move_dir } => {
                            if hud_side < 0.0 {
                                40.0 + gait_sin * 7.0
                            } else {
                                -move_dir * 16.0 - gait_sin * 11.0
                            }
                        }
                        MotionStyle::TinkerHud { hud_side, intense } => {
                            if hud_side < 0.0 {
                                44.0 + gait_sin * if intense { 18.0 } else { 11.0 }
                            } else {
                                8.0 - (self.gait_phase * 0.5).cos() * 4.0
                            }
                        }
                        MotionStyle::WorkAction {
                            variant: WorkVariant::InspectCode,
                        }
                        | MotionStyle::PlayWindowButtons => 26.0 + gait_sin * 6.0,
                        MotionStyle::WorkAction {
                            variant: WorkVariant::HologramPad,
                        } => 14.0 + breath_sin * 3.0,
                        MotionStyle::PlayTeaBreak => -12.0 + gait_sin.max(0.0) * 5.0,
                        MotionStyle::PlayWindowTitle => 18.0 + gait_sin * 10.0,
                        MotionStyle::Walk { .. } => gait_sin * 16.0,
                        MotionStyle::PlayIcon => 8.0 + gait_sin.max(0.0) * 18.0,
                        MotionStyle::PlayStartMenu => 24.0 + gait_sin * 14.0,
                        MotionStyle::PlayTray => 10.0 + gait_sin * 8.0,
                        MotionStyle::WindowDropStartled => 42.0,
                        MotionStyle::WindowDropGlide { .. } => 36.0 + gait_sin * 12.0,
                        _ => {
                            breath_sin * 3.0
                                + match activity {
                                    PetActivity::Happy => -16.0 + gait_sin * 10.0,
                                    PetActivity::Playing => -12.0 + gait_sin * 9.0,
                                    _ => 0.0,
                                }
                        }
                    },
                    "arm_right" => match motion {
                        MotionStyle::PushHud { push_side, .. } => {
                            -push_side * 30.0 + (self.gait_phase + 0.5).sin() * 7.0
                        }
                        MotionStyle::PullHud { hud_side, move_dir } => {
                            if hud_side > 0.0 {
                                -40.0 - gait_sin * 7.0
                            } else {
                                -move_dir * 16.0 + gait_sin * 11.0
                            }
                        }
                        MotionStyle::TinkerHud { hud_side, intense } => {
                            if hud_side > 0.0 {
                                -44.0 - gait_sin * if intense { 18.0 } else { 11.0 }
                            } else {
                                -8.0 + (self.gait_phase * 0.5).cos() * 4.0
                            }
                        }
                        MotionStyle::WorkAction {
                            variant: WorkVariant::HologramPad,
                        } => -22.0 - gait_sin * 10.0,
                        MotionStyle::WorkAction {
                            variant: WorkVariant::InspectCode,
                        } => -6.0 + breath_sin * 3.0,
                        MotionStyle::PlayWindowButtons => -10.0 - breath_sin * 3.0,
                        MotionStyle::PlayTeaBreak => 14.0 - gait_sin.max(0.0) * 6.0,
                        MotionStyle::PlayWindowTitle => -18.0 - gait_sin * 10.0,
                        MotionStyle::Walk { .. } => -gait_sin * 16.0,
                        MotionStyle::PlayIcon => -6.0 + (self.gait_phase * 0.5).sin() * 5.0,
                        MotionStyle::PlayStartMenu => -24.0 - gait_sin * 14.0,
                        MotionStyle::PlayTray => -14.0 - gait_sin * 11.0,
                        MotionStyle::WindowDropStartled => -42.0,
                        MotionStyle::WindowDropGlide { .. } => -36.0 - gait_sin * 12.0,
                        _ => {
                            -breath_sin * 3.0
                                + match activity {
                                    PetActivity::Happy => 16.0 - gait_sin * 10.0,
                                    PetActivity::Playing => 12.0 - gait_sin * 9.0,
                                    _ => 0.0,
                                }
                        }
                    },
                    "sit_leg_left" => {
                        let amp = match (motion, activity) {
                            (MotionStyle::PlayDangle, _) => 17.0,
                            (MotionStyle::TinkerHud { intense: true, .. }, _) => 15.0,
                            (MotionStyle::PlayWindowButtons | MotionStyle::PlayWindowTitle, _) => 12.0,
                            (MotionStyle::PlayTeaBreak, _) => 5.0,
                            (_, PetActivity::Happy) => 13.0,
                            (_, PetActivity::Playing) => 11.0,
                            _ => 7.5,
                        };
                        gait_sin * amp
                    }
                    "sit_leg_right" => {
                        let amp = match (motion, activity) {
                            (MotionStyle::PlayDangle, _) => 17.0,
                            (MotionStyle::TinkerHud { intense: true, .. }, _) => 15.0,
                            (MotionStyle::PlayWindowButtons | MotionStyle::PlayWindowTitle, _) => 12.0,
                            (MotionStyle::PlayTeaBreak, _) => 5.0,
                            (_, PetActivity::Happy) => 13.0,
                            (_, PetActivity::Playing) => 11.0,
                            _ => 7.5,
                        };
                        -gait_sin * amp
                    }
                    "leg_left" => match motion {
                        MotionStyle::Walk { .. } => -gait_sin * 18.0,
                        MotionStyle::PushHud { .. } => -gait_sin * 15.0,
                        MotionStyle::PullHud { .. } => -gait_sin * 16.0,
                        MotionStyle::WindowDropGlide { .. } => gait_sin * 21.0,
                        MotionStyle::WindowDropStartled => -10.0,
                        _ if activity == PetActivity::Strolling => gait_sin * 11.0,
                        _ => 0.0,
                    },
                    "leg_right" => match motion {
                        MotionStyle::Walk { .. } => gait_sin * 18.0,
                        MotionStyle::PushHud { .. } => gait_sin * 15.0,
                        MotionStyle::PullHud { .. } => gait_sin * 16.0,
                        MotionStyle::WindowDropGlide { .. } => -gait_sin * 21.0,
                        MotionStyle::WindowDropStartled => 10.0,
                        _ if activity == PetActivity::Strolling => -gait_sin * 11.0,
                        _ => 0.0,
                    },
                    _ => 0.0,
                };
                let motion_limit = match motion {
                    MotionStyle::PushHud { .. }
                    | MotionStyle::PullHud { .. }
                    | MotionStyle::TinkerHud { .. }
                    | MotionStyle::WindowDropStartled
                    | MotionStyle::WindowDropGlide { .. }
                    | MotionStyle::PlayStartMenu => 48.0,
                    _ => part.spring.as_ref().map(|s| s.max_angle_deg).unwrap_or(18.0),
                };
                let max_deg = part
                    .spring
                    .as_ref()
                    .map(|s| s.max_angle_deg)
                    .unwrap_or(18.0)
                    .max(motion_limit);
                let _ = spring.update(dt, (ambient + drag_angle * 0.45).clamp(-max_deg, max_deg));
            }
        }

        // Particles update & emitters
        for p in &mut self.particles {
            p.age += dt;
            p.pos[0] += p.vel[0] * dt;
            p.pos[1] += p.vel[1] * dt;
        }
        self.particles.retain(|p| p.age < p.lifetime);

        if activity == PetActivity::Sleeping {
            self.sleep_zzz_accum += dt;
            if self.sleep_zzz_accum >= 1.15 {
                self.sleep_zzz_accum = 0.0;
                let z_y = if posture == PetPosture::PerchedWindow {
                    PET_SEAT_Y - 82.0
                } else {
                    PET_SEAT_Y - 108.0
                };
                self.particles.push(Particle {
                    kind: ParticleKind::Zzz,
                    pos: [PET_ANCHOR_X + 36.0, z_y],
                    vel: [10.0, -24.0],
                    age: 0.0,
                    lifetime: 1.8,
                    size: 15.0,
                });
            }
        } else if activity == PetActivity::Working
            || matches!(
                motion,
                MotionStyle::PushHud { .. }
                    | MotionStyle::PullHud { .. }
                    | MotionStyle::TinkerHud { .. }
                    | MotionStyle::WorkAction { .. }
                    | MotionStyle::WindowDropGlide { .. }
            )
        {
            self.work_star_accum += dt;
            let emit_period = match motion {
                MotionStyle::WindowDropGlide { .. } => 0.28,
                MotionStyle::TinkerHud { intense: true, .. } => 0.24,
                MotionStyle::TinkerHud { intense: false, .. } => 0.48,
                _ => 0.45,
            };
            if self.work_star_accum >= emit_period {
                self.work_star_accum = 0.0;
                let phase = (self.time * 3.7).sin();
                let (px, py, vy) = match motion {
                    MotionStyle::PushHud { push_side, .. } => (
                        PET_ANCHOR_X + push_side * 46.0,
                        PET_SEAT_Y - 76.0 + phase * 14.0,
                        -18.0,
                    ),
                    MotionStyle::PullHud { hud_side, .. } => (
                        PET_ANCHOR_X + hud_side * 44.0,
                        PET_SEAT_Y - 78.0 + phase * 12.0,
                        -18.0,
                    ),
                    MotionStyle::TinkerHud { hud_side, .. } => (
                        PET_ANCHOR_X + hud_side * 66.0,
                        PET_SEAT_Y - 78.0 + phase * 12.0,
                        -22.0,
                    ),
                    MotionStyle::WindowDropGlide { .. } => {
                        (PET_ANCHOR_X + phase * 28.0, PET_SEAT_Y - 125.0, -44.0)
                    }
                    _ => (PET_ANCHOR_X - 54.0 + phase * 18.0, PET_SEAT_Y - 92.0, -26.0),
                };
                self.particles.push(Particle {
                    kind: ParticleKind::Star,
                    pos: [px, py],
                    vel: [phase * 8.0, vy],
                    age: 0.0,
                    lifetime: 0.9,
                    size: 11.0,
                });
            }
        } else if activity == PetActivity::Playing {
            self.work_star_accum += dt;
            if self.work_star_accum >= 0.85 {
                self.work_star_accum = 0.0;
                let phase = (self.time * 2.9).sin();
                let kind = if matches!(
                    motion,
                    MotionStyle::PlayStartMenu | MotionStyle::PlayTeaBreak | MotionStyle::PlayWindowTitle
                ) && phase > 0.2
                {
                    ParticleKind::Heart
                } else {
                    ParticleKind::Star
                };
                self.particles.push(Particle {
                    kind,
                    pos: [PET_ANCHOR_X + phase * 34.0, PET_SEAT_Y - 98.0],
                    vel: [phase * 6.0, -22.0],
                    age: 0.0,
                    lifetime: 1.05,
                    size: 10.5,
                });
            }
        }

        self.last_quads = self.build_draw_quads(
            posture,
            activity,
            expression,
            motion,
            squash_x,
            squash_y,
            drag_angle,
            assets,
            pet_scale,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn build_draw_quads(
        &self,
        posture: PetPosture,
        activity: PetActivity,
        expression: Expression,
        motion: MotionStyle,
        squash_x: f32,
        squash_y: f32,
        drag_angle_deg: f32,
        assets: &PuppetAssets,
        pet_scale: f32,
    ) -> Vec<DrawQuad> {
        let base_scale = 0.68 * pet_scale;
        let breath = self.breath_phase.sin() * 2.0;
        let hop_x = self.hop_x_smooth;
        let hop_y = self.hop_y_smooth;

        // 1. Dedicated full-body poses ONLY for Dragged & Sleeping (window-lying vs corner-curled)
        if posture == PetPosture::Dragged {
            if let Some(quads) = self.single_pose_quad(
                "drag",
                base_scale,
                squash_x,
                squash_y,
                drag_angle_deg.to_radians(),
                0.0,
                false,
                assets,
            ) {
                return quads;
            }
        }

        if activity == PetActivity::Sleeping {
            let pose_key = if posture == PetPosture::PerchedWindow {
                "lie_window"
            } else {
                "sleep_corner"
            };
            if let Some(quads) = self.single_pose_quad(
                pose_key,
                base_scale,
                squash_x,
                squash_y,
                0.0,
                self.breath_phase.sin() * 1.4,
                false,
                assets,
            ) {
                return quads;
            }
        }

        // 2. Articulated Cutout Rig: Seated Rig when PerchedWindow or dangling feet on Taskbar/Window elements
        let use_sit_rig = (posture == PetPosture::PerchedWindow
            || matches!(
                motion,
                MotionStyle::PlayDangle | MotionStyle::PlayWindowButtons | MotionStyle::PlayWindowTitle
            ))
            && !assets.rig.sit_parts.is_empty();
        let (bones, specs, indices): (&BonesConfig, &[PartSpec], &[usize]) = if use_sit_rig {
            (
                assets.rig.sit_bones.as_ref().unwrap_or(&assets.rig.bones),
                &assets.rig.sit_parts,
                &assets.sorted_sit_indices,
            )
        } else {
            (
                &assets.rig.bones,
                &assets.rig.parts,
                &assets.sorted_part_indices,
            )
        };

        let active_expr = if self.blink_duration > 0.0
            && !matches!(expression, Expression::Aggrieved | Expression::Surprised)
        {
            Expression::WinkLaugh
        } else {
            expression
        };
        let fallback_key = match active_expr {
            Expression::Jitome | Expression::Drowsy => "calm",
            Expression::Smug => "smile",
            Expression::Starry => "wink_laugh",
            _ => active_expr.as_str(),
        };
        let expr_tex_id = assets
            .rig
            .expressions
            .get(active_expr.as_str())
            .or_else(|| assets.rig.expressions.get(fallback_key))
            .cloned()
            .unwrap_or_else(|| "expressions/smile.png".into());

        // Align seat/feet onto PET_SEAT_Y
        let root_ref = bones.root_pos;
        let root_screen_x = PET_ANCHOR_X + hop_x;
        let root_screen_y = if use_sit_rig {
            PET_SEAT_Y - 34.0 * base_scale + hop_y
        } else {
            PET_SEAT_Y - 93.0 * base_scale + hop_y
        };
        let head_angle_rad = specs
            .iter()
            .find(|p| p.is_expression_plate || p.anim_role.as_deref() == Some("head"))
            .map(|p| {
                let s = self.part_springs.get(&p.id).map(|sp| sp.value()).unwrap_or(0.0);
                (p.base_angle_deg + s).to_radians()
            })
            .or_else(|| self.part_springs.get("head_plate").map(|s| s.value().to_radians()))
            .or_else(|| self.part_springs.get("head").map(|s| s.value().to_radians()))
            .unwrap_or(0.0);

        let mut quads = Vec::with_capacity(indices.len() + 1);
        for &idx in indices {
            let part = &specs[idx];
            let tex_id = if part.is_expression_plate {
                &expr_tex_id
            } else {
                &part.texture
            };
            let Some(tex) = assets.textures.get(tex_id) else {
                continue;
            };

            let bone_ref = PuppetAssets::bone_origin_for(bones, part.parent);
            let (ox, oy) = if part.parent == BoneParent::Head
                && !part.is_expression_plate
                && head_angle_rad.abs() > 1e-4
            {
                let c = head_angle_rad.cos();
                let s = head_angle_rad.sin();
                (
                    part.offset[0] * c - part.offset[1] * s,
                    part.offset[0] * s + part.offset[1] * c,
                )
            } else {
                (part.offset[0], part.offset[1])
            };
            let mut rel_x = (bone_ref[0] - root_ref[0] + ox) * base_scale;
            let mut rel_y = (bone_ref[1] - root_ref[1] + oy) * base_scale;

            if matches!(part.parent, BoneParent::Torso | BoneParent::Head) {
                rel_y += breath * 0.7;
            }
            if part.parent == BoneParent::Head {
                rel_x += self.look_x.value() * 1.8;
                rel_y += self.look_y.value() * 1.4 + breath * 0.35 + self.work_lean_smooth * 2.2;
            }
            if part.anim_role.as_deref() == Some("orbit_star") {
                if matches!(motion, MotionStyle::WindowDropGlide { .. }) {
                    rel_x += self.orbit_phase.cos() * 14.0;
                    rel_y -= 42.0 + (self.orbit_phase * 1.2).sin() * 5.0;
                } else {
                    rel_x += self.orbit_phase.cos() * 6.0;
                    rel_y += (self.orbit_phase * 1.4).sin() * 7.0;
                }
            }

            let spring_deg = self
                .part_springs
                .get(&part.id)
                .map(|s| s.value())
                .unwrap_or(0.0);
            let inherited_head_rad = if part.parent == BoneParent::Head && !part.is_expression_plate {
                head_angle_rad
            } else {
                0.0
            };
            let total_rad = (part.base_angle_deg + spring_deg).to_radians() + inherited_head_rad;

            let sx = part.scale * base_scale * squash_x;
            let sy = part.scale_y.unwrap_or(part.scale) * base_scale * squash_y;
            let w = tex.width as f32 * sx;
            let h = tex.height as f32 * sy;

            let hit_zone = if part.id == "tail"
                || matches!(part.anim_role.as_deref(), Some("tail") | Some("cape"))
            {
                PetHitZone::Tail
            } else if part.parent == BoneParent::Head {
                PetHitZone::Head
            } else {
                PetHitZone::Body
            };

            quads.push(DrawQuad {
                texture_id: tex_id.clone(),
                pos: [
                    root_screen_x + rel_x * squash_x,
                    root_screen_y + rel_y * squash_y,
                ],
                size: [w, h],
                anchor: part.anchor,
                angle_rad: total_rad,
                tint: [1.0, 1.0, 1.0, 1.0],
                hit_zone,
            });
        }

        // 3. Handheld/floating interactive prop overlay
        if let Some(prop_key) = self.active_prop {
            if self.prop_alpha > 0.01 {
                if let Some(tex_id) = assets.rig.props.get(prop_key) {
                    if let Some(tex) = assets.textures.get(tex_id) {
                        let hud_side = match motion {
                            MotionStyle::TinkerHud { hud_side, .. } => hud_side,
                            _ => -1.0,
                        };
                        let pop = 0.72 + 0.28 * self.prop_alpha;
                        let (target_px, pos, angle_rad) = match prop_key {
                            "wrench" => (
                                44.0,
                                [
                                    root_screen_x + hud_side * 58.0,
                                    root_screen_y - 12.0 + self.breath_phase.sin() * 1.5,
                                ],
                                hud_side * (-0.35 + self.gait_phase.sin() * 0.42),
                            ),
                            "quill_pad" => (
                                56.0,
                                [
                                    root_screen_x + 56.0,
                                    root_screen_y - 10.0 + self.gait_phase.sin() * 2.5,
                                ],
                                -0.08 + (self.gait_phase * 0.6).cos() * 0.06,
                            ),
                            "magnifier" => (
                                48.0,
                                [
                                    root_screen_x - 44.0 + (self.gait_phase * 0.6).cos() * 3.0,
                                    root_screen_y - 34.0 + self.gait_phase.sin() * 3.0,
                                ],
                                0.22 + self.gait_phase.sin() * 0.14,
                            ),
                            _ => (
                                42.0,
                                [
                                    root_screen_x + 28.0,
                                    root_screen_y + 2.0 - self.gait_phase.sin().max(0.0) * 6.0,
                                ],
                                -0.05 - self.gait_phase.sin().max(0.0) * 0.14,
                            ),
                        };
                        let s = (target_px * pet_scale * pop)
                            / tex.width.max(tex.height).max(1) as f32;
                        quads.push(DrawQuad {
                            texture_id: tex_id.clone(),
                            pos,
                            size: [tex.width as f32 * s, tex.height as f32 * s],
                            anchor: [0.5, 0.5],
                            angle_rad,
                            tint: [1.0, 1.0, 1.0, self.prop_alpha],
                            hit_zone: PetHitZone::Body,
                        });
                    }
                }
            }
        }

        quads
    }

    #[allow(clippy::too_many_arguments)]
    fn single_pose_quad(
        &self,
        pose_key: &str,
        base_scale: f32,
        squash_x: f32,
        squash_y: f32,
        angle_rad: f32,
        y_bob: f32,
        with_star: bool,
        assets: &PuppetAssets,
    ) -> Option<Vec<DrawQuad>> {
        let pose = assets.rig.poses.get(pose_key)?;
        let tex = assets.textures.get(&pose.texture)?;
        let s = pose.scale * base_scale;
        let w = tex.width as f32 * s * squash_x;
        let h = tex.height as f32 * s * squash_y;

        let mut quads = vec![DrawQuad {
            texture_id: pose.texture.clone(),
            pos: [PET_ANCHOR_X, PET_SEAT_Y + y_bob],
            size: [w, h],
            anchor: pose.anchor,
            angle_rad,
            tint: [1.0, 1.0, 1.0, 1.0],
            hit_zone: PetHitZone::Body,
        }];

        if with_star {
            if let Some(star_part) = assets
                .rig
                .parts
                .iter()
                .find(|p| p.anim_role.as_deref() == Some("orbit_star"))
            {
                if let Some(star_tex) = assets.textures.get(&star_part.texture) {
                    let orbit_x = PET_ANCHOR_X - 70.0 + self.orbit_phase.cos() * 6.0;
                    let orbit_y = PET_SEAT_Y - 105.0 + (self.orbit_phase * 1.4).sin() * 6.0;
                    let ss = star_part.scale * base_scale * 0.9;
                    quads.push(DrawQuad {
                        texture_id: star_part.texture.clone(),
                        pos: [orbit_x, orbit_y],
                        size: [star_tex.width as f32 * ss, star_tex.height as f32 * ss],
                        anchor: [0.5, 0.5],
                        angle_rad: self.orbit_phase.sin() * 0.18,
                        tint: [1.0, 1.0, 1.0, 1.0],
                        hit_zone: PetHitZone::Body,
                    });
                }
            }
        }
        Some(quads)
    }

    pub fn draw_quads(&self) -> &[DrawQuad] {
        &self.last_quads
    }

    pub fn hit_test(&self, assets: &PuppetAssets, px: f32, py: f32) -> PetHitZone {
        for q in self.last_quads.iter().rev() {
            if let Some(tex) = assets.textures.get(&q.texture_id) {
                if q.hit_test(tex, px, py) {
                    if q.hit_zone == PetHitZone::Tail {
                        return PetHitZone::Tail;
                    }
                    if q.hit_zone == PetHitZone::Head || py < PET_SEAT_Y - 96.0 {
                        return PetHitZone::Head;
                    }
                    return PetHitZone::Body;
                }
            }
        }
        PetHitZone::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig_schema::{BonesConfig, PartSpec, RigConfig, SpringParams};
    use std::collections::HashMap;

    #[test]
    fn phase_accumulators_stay_continuous_across_hook_activity_switches() {
        let mut parts = Vec::new();
        for (id, role) in [("tail", "tail"), ("arm_left", "arm_left"), ("head_plate", "head")] {
            parts.push(PartSpec {
                id: id.into(),
                texture: "expr_smile".into(),
                parent: BoneParent::Root,
                z_order: 1,
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 0.5,
                scale_y: None,
                base_angle_deg: 0.0,
                spring: Some(SpringParams::default()),
                is_expression_plate: id == "head_plate",
                anim_role: Some(role.into()),
            });
        }
        let assets = PuppetAssets {
            rig: RigConfig {
                version: 2,
                canvas_width: 512.0,
                canvas_height: 512.0,
                hit_scale_ref: 1.0,
                bones: BonesConfig {
                    root_pos: [256.0, 300.0],
                    torso_offset: [0.0, 0.0],
                    head_offset: [0.0, -56.0],
                },
                sit_bones: None,
                parts,
                sit_parts: Vec::new(),
                expressions: HashMap::new(),
                poses: HashMap::new(),
                props: HashMap::new(),
                ui: None,
            },
            textures: HashMap::new(),
            sorted_part_indices: vec![0, 1, 2],
            sorted_sit_indices: Vec::new(),
        };

        let mut ctrl = PuppetController::new(&assets);
        for _ in 0..1200 {
            ctrl.update(
                1.0 / 60.0,
                PetPosture::CornerRest,
                PetActivity::Idle,
                Expression::Smile,
                MotionStyle::None,
                [0.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
        }

        let dt = 1.0 / 60.0;
        let prev_tail = ctrl.part_springs["tail"].value();
        let prev_arm = ctrl.part_springs["arm_left"].value();
        for (act, mot) in [
            (
                PetActivity::Working,
                MotionStyle::WorkAction {
                    variant: WorkVariant::HologramPad,
                },
            ),
            (PetActivity::Happy, MotionStyle::None),
            (
                PetActivity::Working,
                MotionStyle::WorkAction {
                    variant: WorkVariant::InspectCode,
                },
            ),
            (PetActivity::Idle, MotionStyle::None),
        ] {
            ctrl.update(
                dt,
                PetPosture::CornerRest,
                act,
                Expression::Serious,
                mot,
                [0.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
            let dt_tail = (ctrl.part_springs["tail"].value() - prev_tail).abs();
            let dt_arm = (ctrl.part_springs["arm_left"].value() - prev_arm).abs();
            assert!(dt_tail < 4.0, "tail jumped {dt_tail} deg across switch");
            assert!(dt_arm < 4.0, "arm jumped {dt_arm} deg across switch");
        }
    }

    #[test]
    fn hat_and_cape_roles_animate_smoothly_across_states() {
        let mut parts = Vec::new();
        for (id, role) in [("hat_fedora", "hat"), ("cloak_back", "cape")] {
            parts.push(PartSpec {
                id: id.into(),
                texture: "parts/torso_outfit.png".into(),
                parent: BoneParent::Root,
                z_order: 1,
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 0.5,
                scale_y: None,
                base_angle_deg: 0.0,
                spring: Some(SpringParams::default()),
                is_expression_plate: false,
                anim_role: Some(role.into()),
            });
        }
        let assets = PuppetAssets {
            rig: RigConfig {
                version: 2,
                canvas_width: 512.0,
                canvas_height: 512.0,
                hit_scale_ref: 1.0,
                bones: BonesConfig {
                    root_pos: [256.0, 300.0],
                    torso_offset: [0.0, 0.0],
                    head_offset: [0.0, -56.0],
                },
                sit_bones: None,
                parts,
                sit_parts: Vec::new(),
                expressions: HashMap::new(),
                poses: HashMap::new(),
                props: HashMap::new(),
                ui: None,
            },
            textures: HashMap::new(),
            sorted_part_indices: vec![0, 1],
            sorted_sit_indices: Vec::new(),
        };

        let mut ctrl = PuppetController::new(&assets);
        for step in 0..120 {
            let mot = if step < 60 {
                MotionStyle::Walk { dir: 1.0 }
            } else {
                MotionStyle::PlayTeaBreak
            };
            ctrl.update(
                1.0 / 60.0,
                PetPosture::CornerRest,
                PetActivity::Idle,
                Expression::Calm,
                mot,
                [0.4, 0.0],
                0.0,
                &assets,
                1.0,
            );
        }
        let hat_val = ctrl.part_springs["hat_fedora"].value();
        let cape_val = ctrl.part_springs["cloak_back"].value();
        assert!(hat_val.is_finite() && hat_val.abs() <= 12.0, "hat angle out of bounds: {hat_val}");
        assert!(cape_val.is_finite() && cape_val.abs() <= 24.0, "cape angle out of bounds: {cape_val}");
    }

    #[test]
    fn head_children_orbit_and_rotate_with_head_plate() {
        let parts = vec![
            PartSpec {
                id: "head_plate".into(),
                texture: "expressions/calm.png".into(),
                parent: BoneParent::Head,
                z_order: 70,
                anchor: [0.5, 0.905],
                offset: [0.0, 0.0],
                scale: 0.5,
                scale_y: None,
                base_angle_deg: 0.0,
                spring: Some(SpringParams::default()),
                is_expression_plate: true,
                anim_role: Some("head".into()),
            },
            PartSpec {
                id: "hat_fedora".into(),
                texture: "parts/hat_fedora.png".into(),
                parent: BoneParent::Head,
                z_order: 85,
                anchor: [0.5, 0.72],
                offset: [0.0, -83.0],
                scale: 0.5,
                scale_y: None,
                base_angle_deg: 0.0,
                spring: Some(SpringParams::default()),
                is_expression_plate: false,
                anim_role: Some("hat".into()),
            },
        ];
        let mut textures = HashMap::new();
        let blank = image::RgbaImage::new(16, 16);
        let dummy = crate::puppet::LoadedTexture::from_rgba_image("dummy".into(), blank);
        textures.insert("expressions/calm.png".into(), dummy.clone());
        textures.insert("parts/hat_fedora.png".into(), dummy);
        let mut expressions = HashMap::new();
        expressions.insert("calm".into(), "expressions/calm.png".into());

        let assets = PuppetAssets {
            rig: RigConfig {
                version: 2,
                canvas_width: 512.0,
                canvas_height: 512.0,
                hit_scale_ref: 1.0,
                bones: BonesConfig {
                    root_pos: [256.0, 300.0],
                    torso_offset: [0.0, 0.0],
                    head_offset: [0.0, -58.0],
                },
                sit_bones: None,
                parts,
                sit_parts: Vec::new(),
                expressions,
                poses: HashMap::new(),
                props: HashMap::new(),
                ui: None,
            },
            textures,
            sorted_part_indices: vec![0, 1],
            sorted_sit_indices: Vec::new(),
        };

        let mut ctrl = PuppetController::new(&assets);
        for _ in 0..90 {
            ctrl.update(
                1.0 / 60.0,
                PetPosture::CornerRest,
                PetActivity::Idle,
                Expression::Calm,
                MotionStyle::None,
                [360.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
        }
        let quads = ctrl.draw_quads();
        let head_q = quads.iter().find(|q| q.texture_id == "expressions/calm.png").unwrap();
        let hat_q = quads.iter().find(|q| q.texture_id == "parts/hat_fedora.png").unwrap();

        assert!(
            head_q.angle_rad.abs() > 0.04,
            "head_plate must tilt toward cursor; got {}",
            head_q.angle_rad
        );
        assert!(
            (hat_q.angle_rad - head_q.angle_rad).abs() < 0.08
                && hat_q.angle_rad.signum() == head_q.angle_rad.signum(),
            "hat angle {} must track head tilt {}",
            hat_q.angle_rad,
            head_q.angle_rad
        );
        assert!(
            (hat_q.pos[0] - head_q.pos[0]).abs() > 1.5,
            "hat offset must orbit laterally with head tilt (hat_x={}, head_x={})",
            hat_q.pos[0],
            head_q.pos[0]
        );
    }
}
