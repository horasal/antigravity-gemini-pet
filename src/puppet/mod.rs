pub mod controller;
pub mod mesh_rig;
pub mod spring;

use crate::pack_source::PackSource;
use crate::puppet::mesh_rig::MeshRigAssets;
use crate::rig_schema::{BoneParent, BonesConfig, PartSpec, PoseSpec, RigConfig};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};

pub const WINDOW_W: f64 = 600.0;
pub const WINDOW_H: f64 = 400.0;
pub const PET_ANCHOR_X: f32 = 300.0;
pub const PET_SEAT_Y: f32 = 312.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetHitZone {
    None,
    Head,
    Body,
    Tail,
}

#[derive(Debug, Clone)]
pub struct LoadedTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    mask_w: u32,
    mask_h: u32,
    mask: Vec<u8>,
}

impl LoadedTexture {
    pub fn from_rgba_image(_id: String, img: RgbaImage) -> Self {
        let (w, h) = img.dimensions();
        let rgba = img.into_raw();
        let mask_w = (w / 4).max(1);
        let mask_h = (h / 4).max(1);
        let mut mask = vec![0u8; (mask_w * mask_h) as usize];
        for my in 0..mask_h {
            for mx in 0..mask_w {
                let mut max_a = 0u8;
                for dy in 0..4 {
                    for dx in 0..4 {
                        let sx = (mx * 4 + dx).min(w.saturating_sub(1));
                        let sy = (my * 4 + dy).min(h.saturating_sub(1));
                        let a = rgba[((sy * w + sx) * 4 + 3) as usize];
                        if a > max_a {
                            max_a = a;
                        }
                    }
                }
                mask[(my * mask_w + mx) as usize] = max_a;
            }
        }
        Self {
            width: w,
            height: h,
            rgba,
            mask_w,
            mask_h,
            mask,
        }
    }

    pub fn hit_uv(&self, u: f32, v: f32) -> bool {
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return false;
        }
        let mx = ((u * self.mask_w as f32).floor() as u32).min(self.mask_w - 1);
        let my = ((v * self.mask_h as f32).floor() as u32).min(self.mask_h - 1);
        self.mask[(my * self.mask_w + mx) as usize] > 20
    }
}

#[derive(Debug, Clone)]
pub struct DrawQuad {
    pub texture_id: String,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub anchor: [f32; 2],
    pub angle_rad: f32,
    pub tint: [f32; 4],
    pub hit_zone: PetHitZone,
}

impl DrawQuad {
    pub fn hit_test_uv(&self, tex: &LoadedTexture, px: f32, py: f32) -> Option<(f32, f32)> {
        let dx = px - self.pos[0];
        let dy = py - self.pos[1];
        let c = self.angle_rad.cos();
        let s = self.angle_rad.sin();
        let lx = dx * c + dy * s + self.anchor[0] * self.size[0];
        let ly = -dx * s + dy * c + self.anchor[1] * self.size[1];
        let u = lx / self.size[0].max(1.0);
        let v = ly / self.size[1].max(1.0);
        tex.hit_uv(u, v).then_some((u, v))
    }

    #[allow(dead_code)]
    pub fn hit_test(&self, tex: &LoadedTexture, px: f32, py: f32) -> bool {
        self.hit_test_uv(tex, px, py).is_some()
    }
}

pub struct PuppetAssets {
    pub rig: RigConfig,
    pub textures: HashMap<String, LoadedTexture>,
    pub sorted_part_indices: Vec<usize>,
    pub sorted_sit_indices: Vec<usize>,
    pub mesh_assets: Option<MeshRigAssets>,
    pub pack_source: Option<PackSource>,
    pub loaded_outfits: HashSet<String>,
}

impl PuppetAssets {
    pub fn load_from_source(pack: &PackSource) -> Result<Self, String> {
        let rig_rel = crate::rig_schema::resolve_rig_rel(pack, None);
        Self::load_from_source_with_rig(pack, &rig_rel)
    }

    pub fn load_from_source_with_rig(pack: &PackSource, rig_rel: &str) -> Result<Self, String> {
        let raw_toml = pack.read_to_string(rig_rel)?;
        let mut rig: RigConfig = toml::from_str(&raw_toml)
            .map_err(|e| format!("parse {rig_rel} in {}: {e}", pack.path().display()))?;

        if let Some(mesh_cfg) = rig.mesh_rig.clone() {
            let mesh_assets = MeshRigAssets::load(pack, mesh_cfg)?;
            return Ok(Self {
                rig,
                textures: HashMap::new(),
                sorted_part_indices: Vec::new(),
                sorted_sit_indices: Vec::new(),
                mesh_assets: Some(mesh_assets),
                pack_source: Some(pack.clone()),
                loaded_outfits: HashSet::new(),
            });
        }

        let mut textures = HashMap::new();
        let mut load_if_needed = |rel: &str| -> Result<(), String> {
            if !textures.contains_key(rel) {
                let img = pack.load_rgba_image(rel)?;
                textures.insert(rel.to_string(), LoadedTexture::from_rgba_image(rel.to_string(), img));
            }
            Ok(())
        };

        for part in &rig.parts {
            load_if_needed(&part.texture)?;
        }
        for part in &rig.sit_parts {
            load_if_needed(&part.texture)?;
        }
        for rel in rig.expressions.values() {
            load_if_needed(rel)?;
        }
        for pose in rig.poses.values() {
            load_if_needed(&pose.texture)?;
        }
        for rel in rig.props.values() {
            load_if_needed(rel)?;
        }

        rig.parts.sort_by_key(|p| p.z_order);
        rig.sit_parts.sort_by_key(|p| p.z_order);
        let sorted_part_indices = (0..rig.parts.len()).collect();
        let sorted_sit_indices = (0..rig.sit_parts.len()).collect();

        Ok(Self {
            rig,
            textures,
            sorted_part_indices,
            sorted_sit_indices,
            mesh_assets: None,
            pack_source: Some(pack.clone()),
            loaded_outfits: HashSet::new(),
        })
    }

    /// Lazily loads textures referenced by a named cutout outfit so startup stays fast and VRAM stays lean.
    /// Returns `Ok(true)` if new textures were loaded and need GPU upload.
    pub fn ensure_outfit_loaded(&mut self, outfit_id: &str) -> Result<bool, String> {
        if outfit_id.is_empty()
            || outfit_id.eq_ignore_ascii_case("default")
            || self.loaded_outfits.contains(outfit_id)
        {
            return Ok(false);
        }
        let Some(spec) = self.rig.find_outfit(outfit_id).cloned() else {
            return Ok(false);
        };
        let Some(pack) = self.pack_source.as_ref() else {
            return Ok(false);
        };
        let mut newly_loaded = false;
        let mut load_rel = |rel: &str| -> Result<(), String> {
            if !self.textures.contains_key(rel) {
                let img = pack.load_rgba_image(rel)?;
                self.textures.insert(
                    rel.to_string(),
                    LoadedTexture::from_rgba_image(rel.to_string(), img),
                );
                newly_loaded = true;
            }
            Ok(())
        };
        for rel in spec.parts.values() {
            load_rel(rel)?;
        }
        for rel in spec.expressions.values() {
            load_rel(rel)?;
        }
        for rel in spec.poses.values() {
            load_rel(rel)?;
        }
        self.loaded_outfits.insert(spec.id);
        Ok(newly_loaded)
    }

    pub fn resolve_part_texture<'a>(&'a self, part: &'a PartSpec, outfit_id: &str) -> &'a str {
        if !outfit_id.is_empty() && !outfit_id.eq_ignore_ascii_case("default") {
            if let Some(ov) = self
                .rig
                .find_outfit(outfit_id)
                .and_then(|o| o.parts.get(&part.id))
            {
                if self.textures.contains_key(ov.as_str()) {
                    return ov.as_str();
                }
            }
        }
        &part.texture
    }

    pub fn resolve_expression_texture<'a>(&'a self, expr_key: &str, outfit_id: &str) -> Option<&'a str> {
        if !outfit_id.is_empty() && !outfit_id.eq_ignore_ascii_case("default") {
            if let Some(ov) = self
                .rig
                .find_outfit(outfit_id)
                .and_then(|o| o.expressions.get(expr_key))
            {
                if self.textures.contains_key(ov.as_str()) {
                    return Some(ov.as_str());
                }
            }
        }
        self.rig.expressions.get(expr_key).map(String::as_str)
    }

    pub fn resolve_pose_texture<'a>(&'a self, pose_key: &str, outfit_id: &str) -> Option<(&'a PoseSpec, &'a str)> {
        let pose = self.rig.poses.get(pose_key)?;
        if !outfit_id.is_empty() && !outfit_id.eq_ignore_ascii_case("default") {
            if let Some(ov) = self
                .rig
                .find_outfit(outfit_id)
                .and_then(|o| o.poses.get(pose_key))
            {
                if self.textures.contains_key(ov.as_str()) {
                    return Some((pose, ov.as_str()));
                }
            }
        }
        Some((pose, pose.texture.as_str()))
    }

    pub fn bone_origin_for(bones: &BonesConfig, parent: BoneParent) -> [f32; 2] {
        match parent {
            BoneParent::Root => bones.root_pos,
            BoneParent::Torso => [
                bones.root_pos[0] + bones.torso_offset[0],
                bones.root_pos[1] + bones.torso_offset[1],
            ],
            BoneParent::Head => [
                bones.root_pos[0] + bones.torso_offset[0] + bones.head_offset[0],
                bones.root_pos[1] + bones.torso_offset[1] + bones.head_offset[1],
            ],
        }
    }

    pub fn supports_side_peek(&self) -> bool {
        if let Some(mesh) = &self.mesh_assets {
            return mesh.default_poses.contains_key("edge_left")
                && mesh.default_poses.contains_key("edge_right");
        }
        self.rig.poses.contains_key("side_peek_left")
            && self.rig.poses.contains_key("side_peek_right")
    }

    pub fn all_spring_specs(&self) -> Vec<&PartSpec> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for p in self.rig.parts.iter().chain(self.rig.sit_parts.iter()) {
            if p.spring.is_some() && seen.insert(p.id.as_str()) {
                out.push(p);
            }
        }
        out
    }

    pub fn release_cpu_rgba(&mut self) {
        for tex in self.textures.values_mut() {
            tex.rgba = Vec::new();
        }
    }
}
