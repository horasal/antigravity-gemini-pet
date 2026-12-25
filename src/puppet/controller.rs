use crate::puppet::mesh_rig::{
    MeshBehaviorInput, MeshDrawCall, MeshRigController, MeshTextureUpload, MeshVertex,
};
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

#[derive(Debug, Clone, Default)]
pub struct CutoutMoodInput {
    pub tool_category: String,
    pub quota_mood: String,
    pub is_sulking: bool,
    pub is_late_night: bool,
    pub is_talking: bool,
    pub subagent_count: usize,
    pub side_peek_cursor_near: bool,
    pub farewell_progress: Option<f32>,
    pub active_outfit: String,
}

#[derive(Debug, Clone)]
struct CutoutMeshPartMeta {
    role: String,
    tex_w: f32,
    tex_h: f32,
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
    double_blink_pending: bool,
    ear_flick_timer: f32,
    ear_flick_side: i8,
    ear_flick_dur: f32,
    shudder_remaining: f32,
    dizzy_remaining: f32,
    dizzy_star_accum: f32,
    poke_shake_remaining: f32,
    cutout_mood: CutoutMoodInput,
    part_springs: HashMap<String, SecondOrderSpring>,
    squash_spring: SecondOrderSpring,
    drag_swing_spring: SecondOrderSpring,
    look_x: SecondOrderSpring,
    look_y: SecondOrderSpring,
    side_peek_bend_spring: SecondOrderSpring,
    speech_gesture_cooldown: f32,
    pub particles: Vec<Particle>,
    sleep_zzz_accum: f32,
    work_star_accum: f32,
    last_quads: Vec<DrawQuad>,
    last_cutout_meshes: Vec<MeshDrawCall>,
    prev_cutout_mode: Option<u8>,
    prev_cutout_meshes: Vec<MeshDrawCall>,
    pose_crossfade: f32,
    mesh_ctrl: Option<MeshRigController>,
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
        let mesh_ctrl = assets.mesh_assets.as_ref().map(|_| MeshRigController::new());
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
            double_blink_pending: false,
            ear_flick_timer: 2.6,
            ear_flick_side: 1,
            ear_flick_dur: 0.0,
            shudder_remaining: 0.0,
            dizzy_remaining: 0.0,
            dizzy_star_accum: 0.0,
            poke_shake_remaining: 0.0,
            cutout_mood: CutoutMoodInput::default(),
            part_springs,
            squash_spring: SecondOrderSpring::new(3.4, 0.42, 1.1, 1.0),
            drag_swing_spring: SecondOrderSpring::new(2.2, 0.32, 0.85, 0.0),
            look_x: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            look_y: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            side_peek_bend_spring: SecondOrderSpring::new(3.2, 0.48, 0.9, 0.0),
            speech_gesture_cooldown: 0.0,
            particles: Vec::new(),
            sleep_zzz_accum: 0.0,
            work_star_accum: 0.0,
            last_quads: Vec::new(),
            last_cutout_meshes: Vec::new(),
            prev_cutout_mode: None,
            prev_cutout_meshes: Vec::new(),
            pose_crossfade: 1.0,
            mesh_ctrl,
        }
    }

    pub fn is_mesh(&self) -> bool {
        self.mesh_ctrl.is_some()
    }

    pub fn trigger_mesh_override(&mut self, state: &str, duration_secs: f32, gesture: Option<&'static str>) {
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.override_state(state, duration_secs, gesture);
            return;
        }
        // Cutout fallback so celebration/alert/tool reactions visibly animate non-mesh packs too.
        let key = state.to_ascii_lowercase();
        if matches!(gesture, Some("spin") | Some("bounce") | Some("hop"))
            || matches!(key.as_str(), "proud" | "happy" | "celebrate" | "excited")
        {
            self.trigger_bounce(-2.0);
            self.trigger_speech_gesture(crate::dialogue::SpeechGesture::AttentionHop);
        } else if matches!(key.as_str(), "playful" | "smug" | "drawing" | "delegating") {
            self.trigger_speech_gesture(crate::dialogue::SpeechGesture::TailSwish);
        } else if matches!(key.as_str(), "alert" | "shock" | "sad" | "confused" | "critical" | "empty" | "low" | "compacting" | "rival")
        {
            self.trigger_speech_gesture(crate::dialogue::SpeechGesture::EarFlick);
        } else {
            self.trigger_speech_gesture(crate::dialogue::SpeechGesture::SoftNod);
        }
    }

    #[allow(dead_code)]
    pub fn trigger_mesh_gesture(&mut self, gesture: &'static str) {
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.play_gesture(gesture);
        }
    }

    pub fn set_cutout_mood(&mut self, mood: CutoutMoodInput) {
        self.cutout_mood = mood;
    }

    pub fn trigger_cutout_farewell(&mut self) {
        if self.mesh_ctrl.is_some() {
            return;
        }
        self.squash_spring.impulse(-1.6);
        for i in 0..4 {
            let spread = (i as f32 - 1.5) * 18.0;
            self.particles.push(Particle {
                kind: if i % 2 == 0 {
                    ParticleKind::Heart
                } else {
                    ParticleKind::Star
                },
                pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 142.0 - (i as f32 * 4.0)],
                vel: [spread * 0.4, -38.0 - (i as f32 * 5.0)],
                age: 0.0,
                lifetime: 1.25,
                size: 13.0,
            });
        }
    }

    pub fn trigger_cutout_poke(&mut self, event: &str) {
        if self.mesh_ctrl.is_some() {
            return;
        }
        match event {
            "PokeSurprised" => {
                self.trigger_bounce(1.8);
                for (id, s) in &mut self.part_springs {
                    if id.contains("ear") || id == "ahoge" {
                        s.impulse(75.0);
                    }
                }
                for i in 0..2 {
                    let spread = (i as f32 - 0.5) * 32.0;
                    self.particles.push(Particle {
                        kind: ParticleKind::Star,
                        pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 142.0],
                        vel: [spread * 0.45, -36.0],
                        age: 0.0,
                        lifetime: 0.85,
                        size: 11.5,
                    });
                }
            }
            "PokeAnnoyed" => {
                self.poke_shake_remaining = 0.45;
                if let Some(h) = self.part_springs.get_mut("head_plate") {
                    h.impulse(95.0);
                }
                for (id, s) in &mut self.part_springs {
                    if id == "ear_left" {
                        s.impulse(-85.0);
                    } else if id == "ear_right" {
                        s.impulse(85.0);
                    }
                }
            }
            "PokePuffed" => {
                self.squash_spring.impulse(-2.2);
                self.poke_shake_remaining = 0.35;
                for (id, s) in &mut self.part_springs {
                    if id == "ear_left" {
                        s.impulse(-95.0);
                    } else if id == "ear_right" {
                        s.impulse(95.0);
                    }
                }
            }
            "PokeRedhot" => {
                self.shudder_remaining = 1.6;
                self.squash_spring.impulse(2.4);
                for (id, s) in &mut self.part_springs {
                    let dir = if id.contains("left") { -1.0 } else { 1.0 };
                    if id.contains("ear") || id == "ahoge" || id.contains("hair_lock") {
                        s.impulse(120.0 * dir);
                    }
                }
                for i in 0..5 {
                    let spread = (i as f32 - 2.0) * 18.0;
                    self.particles.push(Particle {
                        kind: ParticleKind::Star,
                        pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 148.0],
                        vel: [spread * 0.7, -46.0],
                        age: 0.0,
                        lifetime: 0.95,
                        size: 12.5,
                    });
                }
            }
            "PokeSulk" => {
                self.squash_spring.impulse(-0.9);
                for (id, s) in &mut self.part_springs {
                    if id == "ear_left" {
                        s.impulse(-55.0);
                    } else if id == "ear_right" {
                        s.impulse(55.0);
                    }
                }
            }
            "PokeCoax" => {
                self.shudder_remaining = 0.0;
                self.dizzy_remaining = 0.0;
                self.poke_shake_remaining = 0.0;
                self.squash_spring.impulse(-1.6);
                for i in 0..6 {
                    let spread = (i as f32 - 2.5) * 14.0;
                    self.particles.push(Particle {
                        kind: ParticleKind::Heart,
                        pos: [PET_ANCHOR_X + spread, PET_SEAT_Y - 150.0 - (i as f32 * 5.0)],
                        vel: [spread * 0.35, -36.0 - (i as f32 * 4.0)],
                        age: 0.0,
                        lifetime: 1.35,
                        size: 13.0,
                    });
                }
            }
            _ => {}
        }
    }

    pub fn trigger_cutout_shaken(&mut self) {
        if self.mesh_ctrl.is_some() {
            return;
        }
        self.dizzy_remaining = 3.2;
        self.dizzy_star_accum = 0.0;
        self.squash_spring.impulse(2.2);
        for i in 0..4 {
            let ang = (i as f32) * (TAU * 0.25);
            self.particles.push(Particle {
                kind: ParticleKind::Star,
                pos: [
                    PET_ANCHOR_X + ang.cos() * 34.0,
                    PET_SEAT_Y - 154.0 + ang.sin() * 10.0,
                ],
                vel: [ang.cos() * 16.0, -34.0],
                age: 0.0,
                lifetime: 1.15,
                size: 12.0,
            });
        }
    }

    pub fn draw_meshes(&self) -> &[MeshDrawCall] {
        if let Some(mc) = &self.mesh_ctrl {
            mc.draw_calls()
        } else {
            &self.last_cutout_meshes
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_mesh(
        &mut self,
        dt: f32,
        posture: PetPosture,
        activity: PetActivity,
        cursor_rel: [f32; 2],
        drag_vx: f32,
        input: &MeshBehaviorInput,
        assets: &mut PuppetAssets,
        pet_scale: f32,
    ) -> (Vec<MeshTextureUpload>, Vec<String>) {
        let dt_raw = dt.clamp(0.001, 1.0);
        self.time += dt_raw;
        self.bounce_cooldown = (self.bounce_cooldown - dt_raw).max(0.0);
        self.speech_gesture_cooldown = (self.speech_gesture_cooldown - dt_raw).max(0.0);
        self.side_peek_bend_spring.update(dt_raw, 0.0);

        for p in &mut self.particles {
            p.age += dt_raw;
            p.pos[0] += p.vel[0] * dt_raw;
            p.pos[1] += p.vel[1] * dt_raw;
        }
        self.particles.retain(|p| p.age < p.lifetime);

        if activity == PetActivity::Sleeping {
            self.sleep_zzz_accum += dt_raw;
            if self.sleep_zzz_accum >= 1.15 {
                self.sleep_zzz_accum = 0.0;
                self.particles.push(Particle {
                    kind: ParticleKind::Zzz,
                    pos: [PET_ANCHOR_X + 36.0, PET_SEAT_Y - 122.0],
                    vel: [10.0, -24.0],
                    age: 0.0,
                    lifetime: 1.8,
                    size: 15.0,
                });
            }
        } else if activity == PetActivity::Working {
            self.work_star_accum += dt_raw;
            if self.work_star_accum >= 0.55 {
                self.work_star_accum = 0.0;
                let phase = (self.time * 3.7).sin();
                self.particles.push(Particle {
                    kind: ParticleKind::Star,
                    pos: [PET_ANCHOR_X - 54.0 + phase * 20.0, PET_SEAT_Y - 108.0],
                    vel: [phase * 8.0, -26.0],
                    age: 0.0,
                    lifetime: 0.9,
                    size: 11.0,
                });
            }
        }

        if let (Some(mc), Some(ma)) = (&mut self.mesh_ctrl, &mut assets.mesh_assets) {
            mc.update(dt_raw, posture, activity, cursor_rel, drag_vx, input, ma, pet_scale);
            self.last_quads.clear();
            return ma.take_gpu_sync();
        }
        (Vec::new(), Vec::new())
    }

    pub fn trigger_speech_gesture(&mut self, gesture: crate::dialogue::SpeechGesture) {
        use crate::dialogue::SpeechGesture;
        if self.speech_gesture_cooldown > 0.0 {
            return;
        }
        self.speech_gesture_cooldown = 0.65;
        if let Some(mc) = &mut self.mesh_ctrl {
            match gesture {
                SpeechGesture::EarFlick => {
                    self.ear_flick_side = -self.ear_flick_side;
                    mc.play_gesture(if self.ear_flick_side > 0 {
                        "earFlick"
                    } else {
                        "earFlickL"
                    });
                }
                SpeechGesture::TailSwish => mc.play_gesture("tailSwish"),
                SpeechGesture::AttentionHop => mc.play_gesture("hop"),
                SpeechGesture::SoftNod => mc.play_gesture("nod"),
            }
            return;
        }
        match gesture {
            SpeechGesture::EarFlick => {
                self.ear_flick_side = -self.ear_flick_side;
                self.ear_flick_dur = 0.24;
                let dir = self.ear_flick_side as f32;
                let ear_id = if self.ear_flick_side > 0 {
                    "ear_right"
                } else {
                    "ear_left"
                };
                if let Some(sp) = self.part_springs.get_mut(ear_id) {
                    sp.impulse(dir * 88.0);
                }
                if let Some(sp) = self.part_springs.get_mut("ahoge") {
                    sp.impulse(dir * 42.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hat") {
                    sp.impulse(dir * 14.0);
                }
                self.side_peek_bend_spring.impulse(dir * 5.0);
            }
            SpeechGesture::TailSwish => {
                if let Some(sp) = self.part_springs.get_mut("tail") {
                    sp.impulse(115.0);
                }
                if let Some(sp) = self.part_springs.get_mut("cape") {
                    sp.impulse(45.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hair_lock_left") {
                    sp.impulse(-34.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hair_lock_right") {
                    sp.impulse(34.0);
                }
                self.squash_spring.impulse(-0.65);
                self.side_peek_bend_spring.impulse(6.5);
            }
            SpeechGesture::AttentionHop => {
                self.squash_spring.impulse(-1.45);
                if let Some(sp) = self.part_springs.get_mut("ear_left") {
                    sp.impulse(-55.0);
                }
                if let Some(sp) = self.part_springs.get_mut("ear_right") {
                    sp.impulse(55.0);
                }
                if let Some(sp) = self.part_springs.get_mut("ahoge") {
                    sp.impulse(72.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hat") {
                    sp.impulse(-22.0);
                }
                self.side_peek_bend_spring.impulse(-9.5);
            }
            SpeechGesture::SoftNod => {
                if let Some(sp) = self.part_springs.get_mut("head_plate") {
                    sp.impulse(24.0);
                } else if let Some(sp) = self.part_springs.get_mut("head") {
                    sp.impulse(24.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hair_lock_left") {
                    sp.impulse(-20.0);
                }
                if let Some(sp) = self.part_springs.get_mut("hair_lock_right") {
                    sp.impulse(20.0);
                }
                self.squash_spring.impulse(-0.45);
                self.side_peek_bend_spring.impulse(4.2);
            }
        }
    }

    pub fn trigger_bounce(&mut self, vel: f32) {
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.play_gesture(if vel < -2.0 { "bounce" } else { "hop" });
            return;
        }
        self.squash_spring.impulse(vel);
        self.side_peek_bend_spring.impulse(vel * 4.5);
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

    pub fn clear_poke_shudder(&mut self) {
        self.shudder_remaining = 0.0;
        self.poke_shake_remaining = 0.0;
    }

    pub fn trigger_headpat(&mut self) {
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.override_state("petted", 2.8, Some("nod"));
        } else {
            self.squash_spring.impulse(-1.4);
            self.side_peek_bend_spring.impulse(-6.0);
            for (id, s) in &mut self.part_springs {
                if id.contains("ear") || id == "ahoge" || id == "tail" || id.contains("hair_lock") {
                    s.impulse(64.0);
                } else if id.contains("hat") {
                    s.impulse(18.0);
                } else if id.contains("cape") || id.contains("cloak") {
                    s.impulse(22.0);
                }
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
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.play_gesture("tailSwish");
            return;
        }
        self.squash_spring.impulse(2.0);
        self.side_peek_bend_spring.impulse(10.5);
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
        if self.mesh_ctrl.is_some() {
            return;
        }
        let target_deg = (-vx * 0.025).clamp(-26.0, 26.0);
        self.drag_swing_spring.impulse(target_deg * 0.8);
    }

    pub fn trigger_startled_burst(&mut self) {
        if let Some(mc) = &mut self.mesh_ctrl {
            mc.override_state("surprised", 1.8, Some("gasp"));
        } else {
            self.squash_spring.impulse(2.6);
            for (id, s) in &mut self.part_springs {
                let dir = if id.contains("left") { -1.0 } else { 1.0 };
                s.impulse(120.0 * dir);
            }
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
        if let Some(mc) = &self.mesh_ctrl {
            return mc.has_active_impulse();
        }
        self.blink_duration > 0.0
            || self.ear_flick_dur > 0.0
            || self.pose_crossfade < 0.99
            || self.shudder_remaining > 0.0
            || self.dizzy_remaining > 0.0
            || self.poke_shake_remaining > 0.0
            || (self.squash_spring.value() - 1.0).abs() > 0.015
            || self.squash_spring.velocity().abs() > 0.12
            || self.drag_swing_spring.value().abs() > 0.8
            || self.drag_swing_spring.velocity().abs() > 2.5
            || self.look_x.velocity().abs() > 2.5
            || self.look_y.velocity().abs() > 2.5
            || self.side_peek_bend_spring.value().abs() > 0.35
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
        let dt_raw = dt.clamp(0.001, 1.0);
        let dt = dt_raw.min(0.15);
        self.time += dt_raw;
        self.bounce_cooldown = (self.bounce_cooldown - dt_raw).max(0.0);
        self.speech_gesture_cooldown = (self.speech_gesture_cooldown - dt_raw).max(0.0);
        self.shudder_remaining = (self.shudder_remaining - dt_raw).max(0.0);
        self.dizzy_remaining = (self.dizzy_remaining - dt_raw).max(0.0);
        self.poke_shake_remaining = (self.poke_shake_remaining - dt_raw).max(0.0);
        self.side_peek_bend_spring.update(dt_raw, 0.0);

        let low_energy = matches!(self.cutout_mood.quota_mood.as_str(), "critical" | "empty")
            || self.cutout_mood.is_sulking
            || (self.cutout_mood.is_late_night && activity == PetActivity::Idle);

        // Smooth frequency targets + continuous phase accumulation prevent hook transition snaps
        let target_breath_speed = match (activity, motion) {
            (PetActivity::Sleeping, _) => 1.5,
            (_, MotionStyle::WindowDropStartled) => 5.0,
            (PetActivity::Working, _) => 3.2,
            _ => 2.4,
        };
        let mut target_tail_speed = match motion {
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
        if low_energy {
            target_tail_speed *= 0.6;
        }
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
        let mut target_orbit_speed = match (motion, activity) {
            (MotionStyle::WindowDropGlide { .. }, _) => 4.0,
            (MotionStyle::TinkerHud { .. }, _) => 3.6,
            (MotionStyle::WorkAction { .. }, _) => 3.2,
            (_, PetActivity::Working) => 3.2,
            _ => 1.8,
        };
        if self.cutout_mood.subagent_count > 0 {
            target_orbit_speed += 1.4;
        }
        let s_alpha = 1.0 - (-dt_raw * 6.5).exp();
        self.breath_speed += (target_breath_speed - self.breath_speed) * s_alpha;
        self.tail_speed += (target_tail_speed - self.tail_speed) * s_alpha;
        self.gait_speed += (target_gait_speed - self.gait_speed) * s_alpha;
        self.orbit_speed += (target_orbit_speed - self.orbit_speed) * s_alpha;

        let wrap = TAU * 100.0;
        self.breath_phase = (self.breath_phase + dt_raw * self.breath_speed) % wrap;
        self.tail_phase = (self.tail_phase + dt_raw * self.tail_speed) % wrap;
        self.gait_phase = (self.gait_phase + dt_raw * self.gait_speed) % wrap;
        self.orbit_phase = (self.orbit_phase + dt_raw * self.orbit_speed) % wrap;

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
        let hop_alpha = 1.0 - (-dt_raw * 12.0).exp();
        self.hop_x_smooth += (target_hop_x - self.hop_x_smooth) * hop_alpha;
        self.hop_y_smooth += (target_hop_y - self.hop_y_smooth) * hop_alpha;

        let target_lean = if activity == PetActivity::Working {
            1.0
        } else {
            0.0
        };
        let lean_alpha = 1.0 - (-dt_raw * 8.0).exp();
        self.work_lean_smooth += (target_lean - self.work_lean_smooth) * lean_alpha;

        let desired_prop: Option<&'static str> = match motion {
            MotionStyle::TinkerHud { .. } => Some("wrench"),
            MotionStyle::PlayWindowButtons => Some("magnifier"),
            MotionStyle::PlayTeaBreak => Some("teacup"),
            _ if activity == PetActivity::Working => match self.cutout_mood.tool_category.as_str() {
                "writing" => Some("quill_pad"),
                "reading" | "searching" => Some("magnifier"),
                "running" => {
                    if assets.rig.props.contains_key("terminal") {
                        Some("terminal")
                    } else {
                        Some("wrench")
                    }
                }
                "drawing" => {
                    if assets.rig.props.contains_key("paintbrush") {
                        Some("paintbrush")
                    } else {
                        Some("quill_pad")
                    }
                }
                "delegating" => {
                    if assets.rig.props.contains_key("beacon") {
                        Some("beacon")
                    } else {
                        Some("quill_pad")
                    }
                }
                _ => match motion {
                    MotionStyle::WorkAction {
                        variant: WorkVariant::HologramPad,
                    } => Some("quill_pad"),
                    MotionStyle::WorkAction {
                        variant: WorkVariant::InspectCode,
                    } => Some("magnifier"),
                    _ => None,
                },
            },
            MotionStyle::WorkAction {
                variant: WorkVariant::HologramPad,
            } => Some("quill_pad"),
            MotionStyle::WorkAction {
                variant: WorkVariant::InspectCode,
            } => Some("magnifier"),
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

        // Natural single/double blink (clear active timers on sleep so sleep never locks at 33fps)
        if activity == PetActivity::Sleeping {
            self.blink_duration = 0.0;
            self.double_blink_pending = false;
            self.ear_flick_dur = 0.0;
            self.look_x.update(dt_raw, 0.0);
            self.look_y.update(dt_raw, 0.0);
        } else {
            if self.blink_duration > 0.0 {
                self.blink_duration = (self.blink_duration - dt_raw).max(0.0);
                if self.blink_duration <= 0.0 && self.double_blink_pending {
                    self.double_blink_pending = false;
                    self.blink_timer = 0.14;
                }
            } else {
                self.blink_timer -= dt_raw;
                if self.blink_timer <= 0.0 {
                    self.blink_duration = 0.13;
                    if (self.time * 13.37).sin().abs() < 0.22 {
                        self.double_blink_pending = true;
                        self.blink_timer = 0.14;
                    } else {
                        self.blink_timer = 3.5 + (self.time.sin().abs() * 2.5);
                    }
                }
            }

            // Cat-like asynchronous single-ear flick
            if self.ear_flick_dur > 0.0 {
                self.ear_flick_dur = (self.ear_flick_dur - dt_raw).max(0.0);
            } else {
                self.ear_flick_timer -= dt_raw;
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

            let lx_target = (cursor_rel[0] / 360.0).clamp(-1.0, 1.0);
            self.look_x.update(dt_raw, lx_target);
            self.look_y.update(dt_raw, 0.0);
        }

        let squash_y = self.squash_spring.update(dt_raw, 1.0).clamp(0.80, 1.22);
        let squash_x = (2.0 - squash_y).clamp(0.82, 1.22);

        let drag_target = if posture == PetPosture::Dragged {
            (-drag_vx * 0.022).clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let drag_angle = self.drag_swing_spring.update(dt_raw, drag_target);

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
                    "ear_left" => {
                        let base = match motion {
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
                                let b = (breath_sin * 2.5) + self.look_x.value() * 5.5;
                                match activity {
                                    PetActivity::ErrorShock => -20.0,
                                    PetActivity::Happy => 8.0 + gait_sin * 4.0,
                                    PetActivity::Playing => gait_sin * 7.0,
                                    _ => b,
                                }
                            }
                        };
                        let mood_adj = if self.shudder_remaining > 0.0 {
                            -22.0
                        } else if low_energy {
                            -8.0
                        } else if self.cutout_mood.is_talking {
                            4.5
                        } else {
                            0.0
                        };
                        base + mood_adj
                    }
                    "ear_right" => {
                        let base = match motion {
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
                                let b = -(breath_sin * 2.5) + self.look_x.value() * 5.5;
                                match activity {
                                    PetActivity::ErrorShock => 20.0,
                                    PetActivity::Happy => -8.0 - gait_sin * 4.0,
                                    PetActivity::Playing => -gait_sin * 7.0,
                                    _ => b,
                                }
                            }
                        };
                        let mood_adj = if self.shudder_remaining > 0.0 {
                            22.0
                        } else if low_energy {
                            8.0
                        } else if self.cutout_mood.is_talking {
                            -4.5
                        } else {
                            0.0
                        };
                        base + mood_adj
                    }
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
                    "arm_right" => {
                        if self.cutout_mood.farewell_progress.is_some() {
                            -48.0 + (self.time * 14.0).sin() * 24.0
                        } else {
                            match motion {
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
                            }
                        }
                    }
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
                let _ = spring.update(dt_raw, (ambient + drag_angle * 0.45).clamp(-max_deg, max_deg));
            }
        }

        // Particles update & emitters
        for p in &mut self.particles {
            p.age += dt_raw;
            p.pos[0] += p.vel[0] * dt_raw;
            p.pos[1] += p.vel[1] * dt_raw;
        }
        self.particles.retain(|p| p.age < p.lifetime);

        if activity == PetActivity::Sleeping {
            self.sleep_zzz_accum += dt_raw;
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
            self.work_star_accum += dt_raw;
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
            self.work_star_accum += dt_raw;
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

        if self.dizzy_remaining > 0.0 {
            self.dizzy_star_accum += dt_raw;
            if self.dizzy_star_accum >= 0.45 {
                self.dizzy_star_accum = 0.0;
                let ang = self.time * 4.6;
                self.particles.push(Particle {
                    kind: ParticleKind::Star,
                    pos: [
                        PET_ANCHOR_X + ang.cos() * 34.0,
                        PET_SEAT_Y - 156.0 + ang.sin() * 8.0,
                    ],
                    vel: [ang.sin() * 10.0, -24.0],
                    age: 0.0,
                    lifetime: 0.85,
                    size: 11.0,
                });
            }
        }

        let current_mode: u8 = if self.cutout_mood.farewell_progress.is_some()
            && assets.rig.poses.contains_key("bye")
        {
            7
        } else if posture == PetPosture::Dragged && assets.rig.poses.contains_key("drag") {
            2
        } else if activity == PetActivity::Sleeping {
            if posture == PetPosture::PerchedWindow && assets.rig.poses.contains_key("lie_window") {
                4
            } else if assets.rig.poses.contains_key("sleep_corner") {
                3
            } else {
                0
            }
        } else if posture == PetPosture::SidePeekLeft
            && (assets.rig.poses.contains_key("side_peek_left")
                || assets.rig.poses.contains_key("side_peek_found_left"))
        {
            5
        } else if posture == PetPosture::SidePeekRight
            && (assets.rig.poses.contains_key("side_peek_right")
                || assets.rig.poses.contains_key("side_peek_found_right"))
        {
            6
        } else if (posture == PetPosture::PerchedWindow
            || matches!(
                motion,
                MotionStyle::PlayDangle | MotionStyle::PlayWindowButtons | MotionStyle::PlayWindowTitle
            ))
            && !assets.rig.sit_parts.is_empty()
        {
            1
        } else {
            0
        };

        if let Some(prev_mode) = self.prev_cutout_mode {
            if prev_mode != current_mode && !self.last_cutout_meshes.is_empty() {
                self.prev_cutout_meshes = self.last_cutout_meshes.clone();
                self.pose_crossfade = 0.0;
                self.squash_spring.impulse(-0.9);
            }
        }
        self.prev_cutout_mode = Some(current_mode);
        if self.pose_crossfade < 1.0 {
            self.pose_crossfade = (self.pose_crossfade + dt / 0.13).min(1.0);
        }

        let (quads, metas) = self.build_draw_quads_with_meta(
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
        let cur_meshes = self.build_cutout_meshes(&quads, &metas);
        if self.pose_crossfade < 1.0 && !self.prev_cutout_meshes.is_empty() {
            let t = self.pose_crossfade;
            let ease = t * t * (3.0 - 2.0 * t);
            let mut blended = Vec::with_capacity(self.prev_cutout_meshes.len() + cur_meshes.len());
            for m in &self.prev_cutout_meshes {
                let mut mc = m.clone();
                for v in &mut mc.vertices {
                    v.color[3] *= 1.0 - ease;
                }
                blended.push(mc);
            }
            for mut m in cur_meshes {
                for v in &mut m.vertices {
                    v.color[3] *= ease;
                }
                blended.push(m);
            }
            self.last_cutout_meshes = blended;
        } else {
            self.last_cutout_meshes = cur_meshes;
            if self.pose_crossfade >= 1.0 {
                self.prev_cutout_meshes.clear();
            }
        }
        if let Some(p) = self.cutout_mood.farewell_progress {
            if p > 0.70 {
                let fade = ((1.0 - p) / 0.30).clamp(0.0, 1.0);
                for m in &mut self.last_cutout_meshes {
                    for v in &mut m.vertices {
                        v.color[3] *= fade;
                    }
                }
            }
        }
        self.last_quads = quads;
    }

    #[allow(clippy::too_many_arguments)]
    fn build_draw_quads_with_meta(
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
    ) -> (Vec<DrawQuad>, Vec<CutoutMeshPartMeta>) {
        let base_scale = 0.68 * pet_scale;
        let breath = self.breath_phase.sin() * 2.0;
        let hop_x = self.hop_x_smooth;
        let hop_y = self.hop_y_smooth;
        let shudder_x = if self.shudder_remaining > 0.0 {
            (self.time * 48.0).sin() * 2.4
        } else {
            0.0
        };
        let poke_shake_x = if self.poke_shake_remaining > 0.0 {
            (self.time * 34.0).sin() * 2.0 * (self.poke_shake_remaining / 0.45).min(1.0)
        } else {
            0.0
        };

        // 0. Farewell pose
        if self.cutout_mood.farewell_progress.is_some() {
            if let Some(quads) = self.single_pose_quad(
                "bye",
                base_scale,
                squash_x,
                squash_y,
                (self.time * 7.0).sin() * 0.08,
                -(self.time * 5.0).sin().abs() * 3.0,
                true,
                assets,
            ) {
                let metas = quads
                    .iter()
                    .map(|_| CutoutMeshPartMeta {
                        role: String::new(),
                        tex_w: 1.0,
                        tex_h: 1.0,
                    })
                    .collect();
                return (quads, metas);
            }
        }

        // 0b. Window-side cling & peek poses (blink + pinned-edge soft-body mesh) — sleep always takes priority.
        if activity != PetActivity::Sleeping
            && matches!(posture, PetPosture::SidePeekLeft | PetPosture::SidePeekRight)
        {
            let near = self.cutout_mood.side_peek_cursor_near;
            let is_blinking = self.blink_duration > 0.0;
            let (pose_key, fallback_key, role_name, lean_x) = match posture {
                PetPosture::SidePeekLeft => (
                    if near {
                        "side_peek_found_left"
                    } else if is_blinking {
                        "side_peek_blink_left"
                    } else {
                        "side_peek_left"
                    },
                    "side_peek_left",
                    "side_peek_left",
                    if near { -5.0 } else { 0.0 },
                ),
                _ => (
                    if near {
                        "side_peek_found_right"
                    } else if is_blinking {
                        "side_peek_blink_right"
                    } else {
                        "side_peek_right"
                    },
                    "side_peek_right",
                    "side_peek_right",
                    if near { 5.0 } else { 0.0 },
                ),
            };
            let chosen_key = if assets.rig.poses.contains_key(pose_key) {
                pose_key
            } else {
                fallback_key
            };
            if let Some((pose, pose_tex_id)) =
                assets.resolve_pose_texture(chosen_key, &self.cutout_mood.active_outfit)
            {
                if let Some(tex) = assets.textures.get(pose_tex_id) {
                    let s = pose.scale * base_scale;
                    let w = tex.width as f32 * s * squash_x;
                    let h = tex.height as f32 * s * squash_y;
                    let sway_rad = (self.breath_phase * 0.9).sin() * 0.018;
                    let bob_y = self.breath_phase.sin() * 1.4;
                    let quads = vec![DrawQuad {
                        texture_id: pose_tex_id.to_string(),
                        pos: [PET_ANCHOR_X + lean_x, PET_SEAT_Y - 86.0 + bob_y],
                        size: [w, h],
                        anchor: pose.anchor,
                        angle_rad: sway_rad,
                        tint: [1.0, 1.0, 1.0, 1.0],
                        hit_zone: PetHitZone::Body,
                    }];
                    let metas = vec![CutoutMeshPartMeta {
                        role: role_name.to_string(),
                        tex_w: tex.width.max(1) as f32,
                        tex_h: tex.height.max(1) as f32,
                    }];
                    return (quads, metas);
                }
            }
        }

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
                let metas = quads
                    .iter()
                    .map(|_| CutoutMeshPartMeta {
                        role: String::new(),
                        tex_w: 1.0,
                        tex_h: 1.0,
                    })
                    .collect();
                return (quads, metas);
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
                let metas = quads
                    .iter()
                    .map(|_| CutoutMeshPartMeta {
                        role: String::new(),
                        tex_w: 1.0,
                        tex_h: 1.0,
                    })
                    .collect();
                return (quads, metas);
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

        let should_blink = self.blink_duration > 0.0
            && !matches!(
                expression,
                Expression::Aggrieved
                    | Expression::Surprised
                    | Expression::Dizzy
                    | Expression::Redhot
                    | Expression::Coaxed
                    | Expression::WinkLaugh
            );
        let fallback_key = match expression {
            Expression::Jitome | Expression::Drowsy => "calm",
            Expression::Smug => "smile",
            Expression::Starry => "wink_laugh",
            Expression::Dizzy => "surprised",
            Expression::Redhot => "pout",
            Expression::Coaxed => "shy",
            _ => expression.as_str(),
        };
        let active_outfit = self.cutout_mood.active_outfit.as_str();
        let plate_fallback = specs
            .iter()
            .find(|p| p.is_expression_plate)
            .map(|p| assets.resolve_part_texture(p, active_outfit).to_string());
        let first_expr_tex = assets.rig.expressions.values().next().cloned();
        let resolve_fallback_expr = || {
            assets
                .resolve_expression_texture("smile", active_outfit)
                .or_else(|| assets.resolve_expression_texture("calm", active_outfit))
                .map(str::to_string)
                .or_else(|| plate_fallback.clone())
                .or_else(|| first_expr_tex.clone())
                .unwrap_or_default()
        };
        let expr_tex_id = if should_blink {
            if let Some(blink_tex) = assets.resolve_expression_texture("blink", active_outfit) {
                blink_tex.to_string()
            } else if matches!(
                expression,
                Expression::Smile | Expression::Calm | Expression::Shy | Expression::Smug | Expression::Starry
            ) {
                assets
                    .resolve_expression_texture("wink_laugh", active_outfit)
                    .or_else(|| assets.resolve_expression_texture(expression.as_str(), active_outfit))
                    .or_else(|| assets.resolve_expression_texture(fallback_key, active_outfit))
                    .map(str::to_string)
                    .unwrap_or_else(resolve_fallback_expr)
            } else {
                assets
                    .resolve_expression_texture(expression.as_str(), active_outfit)
                    .or_else(|| assets.resolve_expression_texture(fallback_key, active_outfit))
                    .map(str::to_string)
                    .unwrap_or_else(resolve_fallback_expr)
            }
        } else {
            assets
                .resolve_expression_texture(expression.as_str(), active_outfit)
                .or_else(|| assets.resolve_expression_texture(fallback_key, active_outfit))
                .map(str::to_string)
                .unwrap_or_else(resolve_fallback_expr)
        };

        // Align seat/feet onto PET_SEAT_Y
        let root_ref = bones.root_pos;
        let root_screen_x = PET_ANCHOR_X + hop_x + shudder_x + poke_shake_x;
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
                let base_deg = assets
                    .rig
                    .resolved_part_transform(p, active_outfit)
                    .base_angle_deg;
                (base_deg + s).to_radians()
            })
            .or_else(|| self.part_springs.get("head_plate").map(|s| s.value().to_radians()))
            .or_else(|| self.part_springs.get("head").map(|s| s.value().to_radians()))
            .unwrap_or(0.0);

        let talk_bob = if self.cutout_mood.is_talking {
            (self.time * 13.0).sin() * 1.1
        } else {
            0.0
        };
        let dizzy_x = if self.dizzy_remaining > 0.0 {
            (self.time * 5.5).cos() * 4.5
        } else {
            0.0
        };
        let dizzy_y = if self.dizzy_remaining > 0.0 {
            (self.time * 11.0).sin() * 1.8
        } else {
            0.0
        };

        let mut quads = Vec::with_capacity(indices.len() + 1);
        let mut metas = Vec::with_capacity(indices.len() + 1);
        for &idx in indices {
            let part = &specs[idx];
            let tex_id = if part.is_expression_plate {
                expr_tex_id.as_str()
            } else {
                assets.resolve_part_texture(part, active_outfit)
            };
            let Some(tex) = assets.textures.get(tex_id) else {
                continue;
            };

            let xform = assets.rig.resolved_part_transform(part, active_outfit);
            let bone_ref = PuppetAssets::bone_origin_for(bones, part.parent);
            let (ox, oy) = if part.parent == BoneParent::Head
                && !part.is_expression_plate
                && head_angle_rad.abs() > 1e-4
            {
                let c = head_angle_rad.cos();
                let s = head_angle_rad.sin();
                (
                    xform.offset[0] * c - xform.offset[1] * s,
                    xform.offset[0] * s + xform.offset[1] * c,
                )
            } else {
                (xform.offset[0], xform.offset[1])
            };
            let mut rel_x = (bone_ref[0] - root_ref[0] + ox) * base_scale;
            let mut rel_y = (bone_ref[1] - root_ref[1] + oy) * base_scale;

            if matches!(part.parent, BoneParent::Torso | BoneParent::Head) {
                rel_y += breath * 0.7;
            }
            let role_str = part.anim_role.as_deref().unwrap_or("");
            if part.parent == BoneParent::Head {
                let lx = self.look_x.value();
                let px = match role_str {
                    "hair_back" => -lx * 2.2,
                    "hair_lock_left" | "hair_lock_right" => lx * 0.4,
                    "ear_left" | "ear_right" => lx * 0.8,
                    "head" => lx * 2.2,
                    "hat" | "ahoge" | "clip" => lx * 2.4,
                    _ => lx * 1.4,
                };
                rel_x += px + dizzy_x;
                rel_y += dizzy_y + breath * 0.35 + self.work_lean_smooth * 2.2 + talk_bob;
            }
            if role_str == "orbit_star" {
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
            let total_rad = (xform.base_angle_deg + spring_deg).to_radians() + inherited_head_rad;

            let sx = xform.scale * base_scale * squash_x;
            let sy = xform.scale_y * base_scale * squash_y;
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
                texture_id: tex_id.to_string(),
                pos: [
                    root_screen_x + rel_x * squash_x,
                    root_screen_y + rel_y * squash_y,
                ],
                size: [w, h],
                anchor: xform.anchor,
                angle_rad: total_rad,
                tint: [1.0, 1.0, 1.0, 1.0],
                hit_zone,
            });
            metas.push(CutoutMeshPartMeta {
                role: role_str.to_string(),
                tex_w: tex.width.max(1) as f32,
                tex_h: tex.height.max(1) as f32,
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
                            "paintbrush" => (
                                54.0,
                                [
                                    root_screen_x + 58.0 + (self.gait_phase * 0.8).sin() * 4.5,
                                    root_screen_y - 20.0 + (self.gait_phase * 1.6).cos() * 3.0,
                                ],
                                -0.18 + (self.gait_phase * 0.8).sin() * 0.16,
                            ),
                            "terminal" => (
                                58.0,
                                [
                                    root_screen_x - 56.0,
                                    root_screen_y - 12.0 + self.breath_phase.sin() * 2.2,
                                ],
                                -0.05 + (self.gait_phase * 0.5).sin() * 0.04,
                            ),
                            "beacon" => (
                                52.0,
                                [
                                    root_screen_x - 62.0,
                                    root_screen_y - 46.0 + self.orbit_phase.sin() * 4.0,
                                ],
                                (self.orbit_phase * 0.6).sin() * 0.10,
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
                            texture_id: tex_id.to_string(),
                            pos,
                            size: [tex.width as f32 * s, tex.height as f32 * s],
                            anchor: [0.5, 0.5],
                            angle_rad,
                            tint: [1.0, 1.0, 1.0, self.prop_alpha],
                            hit_zone: PetHitZone::Body,
                        });
                        metas.push(CutoutMeshPartMeta {
                            role: String::new(),
                            tex_w: tex.width.max(1) as f32,
                            tex_h: tex.height.max(1) as f32,
                        });
                    }
                }
            }
        }

        (quads, metas)
    }

    fn build_cutout_meshes(
        &self,
        quads: &[DrawQuad],
        metas: &[CutoutMeshPartMeta],
    ) -> Vec<MeshDrawCall> {
        let mut out = Vec::with_capacity(quads.len());
        let drag_wind = self.drag_swing_spring.value().clamp(-24.0, 24.0) * 0.48;
        for (q, meta) in quads.iter().zip(metas.iter()) {
            let role = meta.role.as_str();
            let lx0 = -q.anchor[0] * q.size[0];
            let ly0 = -q.anchor[1] * q.size[1];

            let call = if role == "tail" && meta.tex_w > meta.tex_h * 1.2 {
                let cols = 10usize;
                let rows = 3usize;
                let ang = q.angle_rad * 0.45;
                let c = ang.cos();
                let s = ang.sin();
                let max_span = q.anchor[0].max(1.0 - q.anchor[0]).max(0.01);
                let wave_amp = q.size[1] * 0.16;
                let spring_bend = (q.angle_rad * 0.55).sin() * q.size[0] * 0.48;
                let mut vertices = Vec::with_capacity((cols + 1) * (rows + 1));
                for r in 0..=rows {
                    let v = r as f32 / rows as f32;
                    for col in 0..=cols {
                        let u = col as f32 / cols as f32;
                        let t = ((u - q.anchor[0]).abs() / max_span).clamp(0.0, 1.0);
                        let bend_y = (wave_amp * (self.tail_phase - t * 2.8).sin() + spring_bend)
                            * t.powf(1.45);
                        let lx = lx0 + u * q.size[0];
                        let ly = ly0 + v * q.size[1] + bend_y;
                        vertices.push(MeshVertex {
                            pos: [q.pos[0] + lx * c - ly * s, q.pos[1] + lx * s + ly * c],
                            uv: [u, v],
                            color: q.tint,
                        });
                    }
                }
                MeshDrawCall {
                    texture_key: q.texture_id.clone(),
                    vertices,
                    indices: grid_indices(cols, rows),
                }
            } else if matches!(
                role,
                "hair_back" | "hair_lock_left" | "hair_lock_right" | "cape"
            ) {
                let cols = 4usize;
                let rows = 10usize;
                let ang = q.angle_rad * 0.45;
                let c = ang.cos();
                let s = ang.sin();
                let max_span = (1.0 - q.anchor[1]).max(0.01);
                let side_offset = match role {
                    "hair_lock_left" => 0.4,
                    "hair_lock_right" => 1.8,
                    _ => 0.0,
                };
                let sway_amp = match role {
                    "hair_back" | "cape" => q.size[0] * 0.035,
                    _ => q.size[0] * 0.075,
                };
                let flare = if matches!(role, "hair_back" | "cape") {
                    q.size[0] * 0.045 * (0.5 + 0.5 * self.breath_phase.sin())
                } else {
                    0.0
                };
                let wind_x = drag_wind
                    + (q.angle_rad * 0.55).sin() * q.size[1] * 0.24
                    - self.look_x.value() * 2.4;
                let mut vertices = Vec::with_capacity((cols + 1) * (rows + 1));
                for r in 0..=rows {
                    let v = r as f32 / rows as f32;
                    let t = ((v - q.anchor[1]) / max_span).clamp(0.0, 1.0);
                    let sway_x =
                        (sway_amp * (self.breath_phase * 1.15 - t * 2.5 + side_offset).sin()
                            + wind_x)
                            * t.powf(1.6);
                    for col in 0..=cols {
                        let u = col as f32 / cols as f32;
                        let flare_x = (u - 0.5) * flare * t.powf(1.8);
                        let lx = lx0 + u * q.size[0] + sway_x + flare_x;
                        let ly = ly0 + v * q.size[1];
                        vertices.push(MeshVertex {
                            pos: [q.pos[0] + lx * c - ly * s, q.pos[1] + lx * s + ly * c],
                            uv: [u, v],
                            color: q.tint,
                        });
                    }
                }
                MeshDrawCall {
                    texture_key: q.texture_id.clone(),
                    vertices,
                    indices: grid_indices(cols, rows),
                }
            } else if matches!(role, "ear_left" | "ear_right") {
                let cols = 3usize;
                let rows = 4usize;
                let c = q.angle_rad.cos();
                let s = q.angle_rad.sin();
                let max_span = q.anchor[1].max(0.01);
                let dir = if role == "ear_left" { -1.0 } else { 1.0 };
                let tip_sway = dir * (self.breath_phase * 1.3).sin() * q.size[0] * 0.035;
                let mut vertices = Vec::with_capacity((cols + 1) * (rows + 1));
                for r in 0..=rows {
                    let v = r as f32 / rows as f32;
                    let t = ((q.anchor[1] - v) / max_span).clamp(0.0, 1.0);
                    let dx = tip_sway * t.powf(1.8);
                    for col in 0..=cols {
                        let u = col as f32 / cols as f32;
                        let lx = lx0 + u * q.size[0] + dx;
                        let ly = ly0 + v * q.size[1];
                        vertices.push(MeshVertex {
                            pos: [q.pos[0] + lx * c - ly * s, q.pos[1] + lx * s + ly * c],
                            uv: [u, v],
                            color: q.tint,
                        });
                    }
                }
                MeshDrawCall {
                    texture_key: q.texture_id.clone(),
                    vertices,
                    indices: grid_indices(cols, rows),
                }
            } else if matches!(role, "side_peek_left" | "side_peek_right") {
                let cols = 8usize;
                let rows = 12usize;
                let c = q.angle_rad.cos();
                let s = q.angle_rad.sin();
                let out_sign = if role == "side_peek_left" { -1.0 } else { 1.0 };
                let flick_pulse = if self.ear_flick_dur > 0.0 {
                    (self.ear_flick_dur / 0.24 * std::f32::consts::PI).sin() * 3.8
                } else {
                    0.0
                };
                let bend = self.side_peek_bend_spring.value().clamp(-14.0, 14.0);
                let mut vertices = Vec::with_capacity((cols + 1) * (rows + 1));
                for r in 0..=rows {
                    let v = r as f32 / rows as f32;
                    let ear_w = (1.0 - (v / 0.34)).clamp(0.0, 1.0).powf(1.4);
                    let hair_w = ((v - 0.42) / 0.58).clamp(0.0, 1.0).powf(1.35);
                    for col in 0..=cols {
                        let u = col as f32 / cols as f32;
                        let pin_t = if role == "side_peek_left" {
                            (1.0 - u).clamp(0.0, 1.0)
                        } else {
                            u.clamp(0.0, 1.0)
                        };
                        let pin_w = pin_t.powf(1.35);
                        let dx = (out_sign
                            * (self.breath_phase.sin() * 2.2
                                + (self.breath_phase * 1.15 - v * 2.4).sin() * 3.2 * hair_w
                                + flick_pulse * ear_w)
                            + self.look_x.value() * 4.0
                            + out_sign * bend * 0.38)
                            * pin_w;
                        let dy = ((self.breath_phase * 0.95 + u * 1.4).sin() * 2.6
                            + self.look_y.value() * 3.2
                            + bend * 0.48
                            - flick_pulse * 0.55 * ear_w)
                            * pin_w;
                        let lx = lx0 + u * q.size[0] + dx;
                        let ly = ly0 + v * q.size[1] + dy;
                        vertices.push(MeshVertex {
                            pos: [q.pos[0] + lx * c - ly * s, q.pos[1] + lx * s + ly * c],
                            uv: [u, v],
                            color: q.tint,
                        });
                    }
                }
                MeshDrawCall {
                    texture_key: q.texture_id.clone(),
                    vertices,
                    indices: grid_indices(cols, rows),
                }
            } else {
                let c = q.angle_rad.cos();
                let s = q.angle_rad.sin();
                let lx1 = (1.0 - q.anchor[0]) * q.size[0];
                let ly1 = (1.0 - q.anchor[1]) * q.size[1];
                let rot = |lx: f32, ly: f32| -> [f32; 2] {
                    [q.pos[0] + lx * c - ly * s, q.pos[1] + lx * s + ly * c]
                };
                MeshDrawCall {
                    texture_key: q.texture_id.clone(),
                    vertices: vec![
                        MeshVertex { pos: rot(lx0, ly0), uv: [0.0, 0.0], color: q.tint },
                        MeshVertex { pos: rot(lx1, ly0), uv: [1.0, 0.0], color: q.tint },
                        MeshVertex { pos: rot(lx1, ly1), uv: [1.0, 1.0], color: q.tint },
                        MeshVertex { pos: rot(lx0, ly1), uv: [0.0, 1.0], color: q.tint },
                    ],
                    indices: vec![0, 1, 2, 0, 2, 3],
                }
            };
            out.push(call);
        }
        out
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
        let (pose, pose_tex_id) =
            assets.resolve_pose_texture(pose_key, &self.cutout_mood.active_outfit)?;
        let tex = assets.textures.get(pose_tex_id)?;
        let s = pose.scale * base_scale;
        let w = tex.width as f32 * s * squash_x;
        let h = tex.height as f32 * s * squash_y;

        let mut quads = vec![DrawQuad {
            texture_id: pose_tex_id.to_string(),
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
                let star_tex_id =
                    assets.resolve_part_texture(star_part, &self.cutout_mood.active_outfit);
                if let Some(star_tex) = assets.textures.get(star_tex_id) {
                    let orbit_x = PET_ANCHOR_X - 70.0 + self.orbit_phase.cos() * 6.0;
                    let orbit_y = PET_SEAT_Y - 105.0 + (self.orbit_phase * 1.4).sin() * 6.0;
                    let ss = star_part.scale * base_scale * 0.9;
                    quads.push(DrawQuad {
                        texture_id: star_tex_id.to_string(),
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
        if let (Some(mc), Some(ma)) = (&self.mesh_ctrl, &assets.mesh_assets) {
            return mc.hit_test(ma, px, py);
        }
        let has_articulated_head = self
            .last_quads
            .iter()
            .any(|q| q.hit_zone == PetHitZone::Head);
        for q in self.last_quads.iter().rev() {
            if let Some(tex) = assets.textures.get(&q.texture_id) {
                if let Some((_u, v)) = q.hit_test_uv(tex, px, py) {
                    if q.hit_zone == PetHitZone::Tail {
                        return PetHitZone::Tail;
                    }
                    if has_articulated_head {
                        return q.hit_zone;
                    }
                    // Single-pose fallback: classify top 45% of quad height as Head (scale/posture independent).
                    if v < 0.45 {
                        return PetHitZone::Head;
                    }
                    return PetHitZone::Body;
                }
            }
        }
        PetHitZone::None
    }
}

fn grid_indices(cols: usize, rows: usize) -> Vec<u32> {
    let mut indices = Vec::with_capacity(cols * rows * 6);
    let stride = (cols + 1) as u32;
    for r in 0..rows as u32 {
        for c in 0..cols as u32 {
            let i0 = r * stride + c;
            let i1 = i0 + 1;
            let i2 = i0 + stride;
            let i3 = i2 + 1;
            indices.extend_from_slice(&[i0, i1, i3, i0, i3, i2]);
        }
    }
    indices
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
                mesh_rig: None,
                ui: None,
                outfits: Vec::new(),
            },
            textures: HashMap::new(),
            sorted_part_indices: vec![0, 1, 2],
            sorted_sit_indices: Vec::new(),
            mesh_assets: None,
            pack_source: None,
            loaded_outfits: std::collections::HashSet::new(),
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
                mesh_rig: None,
                ui: None,
                outfits: Vec::new(),
            },
            textures: HashMap::new(),
            sorted_part_indices: vec![0, 1],
            sorted_sit_indices: Vec::new(),
            mesh_assets: None,
            pack_source: None,
            loaded_outfits: std::collections::HashSet::new(),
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
                mesh_rig: None,
                ui: None,
                outfits: Vec::new(),
            },
            textures,
            sorted_part_indices: vec![0, 1],
            sorted_sit_indices: Vec::new(),
            mesh_assets: None,
            pack_source: None,
            loaded_outfits: std::collections::HashSet::new(),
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

    #[test]
    fn head_cursor_tracking_is_horizontal_only() {
        let pack_zip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs")
            .join("gemini-chibi.zip");
        let src = crate::pack_source::PackSource::open(&pack_zip).expect("open gemini-chibi.zip");
        let assets = PuppetAssets::load_from_source(&src).expect("load gemini-chibi assets");
        let run = |cursor: [f32; 2]| {
            let mut ctrl = PuppetController::new(&assets);
            for _ in 0..90 {
                ctrl.update(
                    1.0 / 60.0,
                    PetPosture::CornerRest,
                    PetActivity::Idle,
                    Expression::Smile,
                    MotionStyle::None,
                    cursor,
                    0.0,
                    &assets,
                    1.0,
                );
            }
            ctrl.draw_quads()
                .iter()
                .find(|q| q.texture_id == "expressions/smile.png")
                .expect("head_plate quad")
                .pos
        };
        let pos_up = run([0.0, -300.0]);
        let pos_down = run([0.0, 300.0]);
        assert!(
            (pos_up[1] - pos_down[1]).abs() < 1e-4,
            "vertical cursor must not shift head Y (up={}, down={})",
            pos_up[1],
            pos_down[1]
        );
        let pos_left = run([-300.0, 0.0]);
        let pos_right = run([300.0, 0.0]);
        assert!(
            pos_right[0] > pos_left[0] + 1.0,
            "horizontal cursor must shift head X (left={}, right={})",
            pos_left[0],
            pos_right[0]
        );
    }

    #[test]
    fn cutout_hybrid_meshes_deform_cleanly_and_use_blink_and_tool_props() {
        let pack_zip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs")
            .join("gemini-chibi.zip");
        let src = crate::pack_source::PackSource::open(&pack_zip).expect("open gemini-chibi.zip");
        let assets = PuppetAssets::load_from_source(&src).expect("load gemini-chibi assets");
        let mut ctrl = PuppetController::new(&assets);

        // Initial standing frame produces soft-body subdivided meshes (>4 verts) with finite coords
        ctrl.update(
            1.0 / 60.0,
            PetPosture::Grounded,
            PetActivity::Idle,
            Expression::Serious,
            MotionStyle::None,
            [12.0, -6.0],
            0.0,
            &assets,
            1.0,
        );
        let meshes = ctrl.draw_meshes();
        assert!(!meshes.is_empty(), "expected hybrid cutout meshes");
        for tex_key in [
            "parts/tail.png",
            "parts/hair_back.png",
            "parts/hair_lock_left.png",
            "parts/hair_lock_right.png",
        ] {
            let m = meshes
                .iter()
                .find(|c| c.texture_key == tex_key)
                .unwrap_or_else(|| panic!("missing mesh for {tex_key}"));
            assert!(
                m.vertices.len() > 4 && m.indices.len() > 6,
                "expected subdivided soft-body mesh for {tex_key}, got {} verts",
                m.vertices.len()
            );
            for v in &m.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
        }

        // Dedicated blink expression overrides Serious without flashing wink_laugh
        ctrl.blink_duration = 0.1;
        ctrl.update(
            1.0 / 60.0,
            PetPosture::Grounded,
            PetActivity::Idle,
            Expression::Serious,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert!(
            ctrl.draw_meshes()
                .iter()
                .any(|m| m.texture_key == "expressions/blink.png"),
            "expected blink.png when blinking during Serious"
        );
        assert!(
            !ctrl
                .draw_meshes()
                .iter()
                .any(|m| m.texture_key == "expressions/wink_laugh.png"),
            "must not flash wink_laugh.png during Serious blink"
        );
        ctrl.blink_duration = 0.0;

        // Tool-category props activate cleanly in Working state
        for (cat, expected_tex) in [
            ("drawing", "parts/prop_paintbrush.png"),
            ("running", "parts/prop_terminal.png"),
            ("delegating", "parts/prop_beacon.png"),
        ] {
            ctrl.set_cutout_mood(CutoutMoodInput {
                tool_category: cat.into(),
                ..Default::default()
            });
            for _ in 0..35 {
                ctrl.update(
                    1.0 / 60.0,
                    PetPosture::Grounded,
                    PetActivity::Working,
                    Expression::Serious,
                    MotionStyle::None,
                    [0.0, 0.0],
                    0.0,
                    &assets,
                    1.0,
                );
            }
            assert!(
                ctrl.draw_meshes().iter().any(|m| m.texture_key == expected_tex),
                "expected prop {expected_tex} for tool_category={cat}"
            );
        }

        // Mode switch Grounded -> Dragged triggers 130ms crossfade with blended finite geometry
        ctrl.update(
            1.0 / 60.0,
            PetPosture::Dragged,
            PetActivity::Idle,
            Expression::Pout,
            MotionStyle::None,
            [0.0, 0.0],
            20.0,
            &assets,
            1.0,
        );
        assert!(ctrl.pose_crossfade < 1.0, "expected active crossfade on mode switch");
        for m in ctrl.draw_meshes() {
            for v in &m.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite() && v.color[3].is_finite());
            }
        }

        // Redhot poke and shaken reactions remain numerically finite
        ctrl.trigger_cutout_poke("PokeRedhot");
        ctrl.trigger_cutout_shaken();
        for _ in 0..10 {
            ctrl.update(
                1.0 / 60.0,
                PetPosture::Grounded,
                PetActivity::ErrorShock,
                Expression::Redhot,
                MotionStyle::None,
                [0.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
        }
        for m in ctrl.draw_meshes() {
            for v in &m.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
        }

        // Window-side peek poses swap cleanly based on cursor proximity & farewell fades alpha
        ctrl.set_cutout_mood(CutoutMoodInput {
            side_peek_cursor_near: false,
            ..Default::default()
        });
        ctrl.update(
            1.0 / 60.0,
            PetPosture::SidePeekLeft,
            PetActivity::Idle,
            Expression::Shy,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        let peek_mesh = ctrl
            .draw_meshes()
            .iter()
            .find(|m| m.texture_key == "poses/side_peek_left.png")
            .expect("expected side_peek_left pose");
        assert_eq!(peek_mesh.vertices.len(), (8 + 1) * (12 + 1));
        assert!(
            peek_mesh
                .vertices
                .iter()
                .all(|v| v.pos[0].is_finite() && v.pos[1].is_finite())
        );

        // Pinned right edge (col == 8, u == 1.0) must remain collinear with zero sway drift
        let pinned_col: Vec<[f32; 2]> = (0..=12)
            .map(|r| peek_mesh.vertices[r * 9 + 8].pos)
            .collect();
        let x0 = pinned_col[0][0];
        let y0 = pinned_col[0][1];
        let dx_edge = pinned_col[12][0] - x0;
        let dy_edge = pinned_col[12][1] - y0;
        let len_edge = dx_edge.hypot(dy_edge).max(1.0);
        for p in &pinned_col {
            let perp = ((p[0] - x0) * dy_edge - (p[1] - y0) * dx_edge).abs() / len_edge;
            assert!(perp < 0.01, "pinned clinging edge drifted by {perp}");
        }

        // Verify blink pose activates during blink_duration when not cursor-near
        assert!(
            assets.rig.poses.contains_key("side_peek_blink_left"),
            "gemini-chibi.zip must define side_peek_blink_left pose"
        );
        ctrl.blink_duration = 0.10;
        ctrl.update(
            1.0 / 60.0,
            PetPosture::SidePeekLeft,
            PetActivity::Idle,
            Expression::Shy,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert!(
            ctrl.draw_meshes()
                .iter()
                .any(|m| m.texture_key == "poses/side_peek_blink_left.png"),
            "expected side_peek_blink_left during blink"
        );
        ctrl.blink_duration = 0.0;

        // Trigger all 4 speech gestures and verify finite geometry
        for g in [
            crate::dialogue::SpeechGesture::EarFlick,
            crate::dialogue::SpeechGesture::TailSwish,
            crate::dialogue::SpeechGesture::AttentionHop,
            crate::dialogue::SpeechGesture::SoftNod,
        ] {
            ctrl.speech_gesture_cooldown = 0.0;
            ctrl.trigger_speech_gesture(g);
            ctrl.update(
                1.0 / 60.0,
                PetPosture::SidePeekLeft,
                PetActivity::Idle,
                Expression::Shy,
                MotionStyle::None,
                [0.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
            for m in ctrl.draw_meshes() {
                for v in &m.vertices {
                    assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
                }
            }
        }

        ctrl.set_cutout_mood(CutoutMoodInput {
            side_peek_cursor_near: true,
            ..Default::default()
        });
        ctrl.update(
            1.0 / 60.0,
            PetPosture::SidePeekLeft,
            PetActivity::Idle,
            Expression::Surprised,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert!(
            ctrl.draw_meshes()
                .iter()
                .any(|m| m.texture_key == "poses/side_peek_found_left.png"),
            "expected side_peek_found_left pose when cursor near"
        );

        ctrl.set_cutout_mood(CutoutMoodInput {
            farewell_progress: Some(0.9),
            ..Default::default()
        });
        for _ in 0..10 {
            ctrl.update(
                1.0 / 60.0,
                PetPosture::Grounded,
                PetActivity::Happy,
                Expression::WinkLaugh,
                MotionStyle::None,
                [0.0, 0.0],
                0.0,
                &assets,
                1.0,
            );
        }
        let bye_mesh = ctrl
            .draw_meshes()
            .iter()
            .find(|m| m.texture_key == "poses/bye.png")
            .expect("expected poses/bye.png during farewell");
        assert!(
            bye_mesh.vertices.iter().all(|v| v.color[3] < 0.5),
            "expected faded alpha at farewell_progress=0.9"
        );
    }

    #[test]
    fn sleep_clears_blink_and_ear_timers_and_cutout_override_animates() {
        let pack_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs")
            .join("gemini-chibi.zip");
        let src = crate::pack_source::PackSource::open(&pack_path).expect("open gemini-chibi.zip");
        let rig_rel = crate::rig_schema::resolve_rig_rel(&src, None);
        let assets = PuppetAssets::load_from_source_with_rig(&src, &rig_rel).expect("load assets");
        let mut ctrl = PuppetController::new(&assets);
        ctrl.blink_duration = 0.12;
        ctrl.double_blink_pending = true;
        ctrl.ear_flick_dur = 0.2;
        ctrl.update(
            0.05,
            PetPosture::CornerRest,
            PetActivity::Sleeping,
            Expression::Calm,
            MotionStyle::None,
            [200.0, -150.0],
            0.0,
            &assets,
            1.0,
        );
        assert_eq!(ctrl.blink_duration, 0.0);
        assert!(!ctrl.double_blink_pending);
        assert_eq!(ctrl.ear_flick_dur, 0.0);

        // Articulated head hit-zone works cleanly on gemini-chibi
        ctrl.update(
            0.05,
            PetPosture::Grounded,
            PetActivity::Idle,
            Expression::Smile,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert_eq!(
            ctrl.hit_test(&assets, PET_ANCHOR_X, PET_SEAT_Y - 125.0),
            PetHitZone::Head
        );

        // trigger_mesh_override on cutout rig produces finite impulse motion
        ctrl.trigger_mesh_override("proud", 2.0, Some("hop"));
        ctrl.update(
            0.05,
            PetPosture::Grounded,
            PetActivity::Idle,
            Expression::Smile,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert!(ctrl.has_active_impulse());
        for m in ctrl.draw_meshes() {
            assert!(m.vertices.iter().all(|v| v.pos[0].is_finite() && v.pos[1].is_finite()));
        }

        // Sleeping must take precedence over SidePeekLeft/SidePeekRight mode selection
        ctrl.update(
            0.05,
            PetPosture::SidePeekLeft,
            PetActivity::Sleeping,
            Expression::Calm,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        let expected_sleep_mode = if assets.rig.poses.contains_key("sleep_corner") {
            3
        } else {
            0
        };
        assert_eq!(ctrl.prev_cutout_mode, Some(expected_sleep_mode));
        ctrl.update(
            0.05,
            PetPosture::SidePeekRight,
            PetActivity::Sleeping,
            Expression::Calm,
            MotionStyle::None,
            [0.0, 0.0],
            0.0,
            &assets,
            1.0,
        );
        assert_eq!(ctrl.prev_cutout_mode, Some(expected_sleep_mode));

        // Mesh controller must never impulse cutout springs or inherit their active impulse flag
        ctrl.mesh_ctrl = Some(MeshRigController::new());
        let prev_vel = ctrl.squash_spring.velocity();
        ctrl.trigger_bounce(-2.4);
        ctrl.trigger_headpat();
        ctrl.trigger_tail_poke();
        ctrl.trigger_drag_velocity(600.0);
        ctrl.trigger_startled_burst();
        assert_eq!(ctrl.squash_spring.velocity(), prev_vel);
    }
}
