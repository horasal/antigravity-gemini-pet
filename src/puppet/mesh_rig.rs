use crate::pack_source::PackSource;
use crate::puppet::spring::SecondOrderSpring;
use crate::puppet::{PET_ANCHOR_X, PET_SEAT_Y, PetHitZone};
use crate::rig_schema::MeshRigConfig;
use crate::state::{PetActivity, PetPosture};
use image::RgbaImage;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::f32::consts::{PI, TAU};

const CELL: f32 = 9.0;
const TAIL_STEP: f32 = 6.0;
const MAX_CACHED_POSES: usize = 12;
const POSE_FADE_SECS: f32 = 0.14;
const STAGE_PIVOT_Y: f32 = 400.0;

#[derive(Debug, Clone, Deserialize)]
pub struct MeshPoseInfo {
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub size: Option<[u32; 2]>,
    #[serde(default)]
    pub eyes: Option<[[f32; 2]; 2]>,
    #[serde(default)]
    pub ahoge: Option<[f32; 2]>,
    #[serde(default, rename = "earL")]
    pub ear_l: Option<[f32; 2]>,
    #[serde(default, rename = "earR")]
    pub ear_r: Option<[f32; 2]>,
    #[serde(default)]
    pub tail: Option<Vec<[f32; 2]>>,
    #[serde(default)]
    pub blink: Option<[f32; 2]>,
    #[serde(default, rename = "tailRect")]
    pub tail_rect: Option<[u32; 4]>,
}

#[derive(Debug, Clone)]
pub struct MeshTextureUpload {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub rgba_premul: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MeshVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct MeshDrawCall {
    pub texture_key: String,
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct MeshBehaviorInput {
    pub tool_category: String,
    pub active_sessions: usize,
    pub subagent_count: usize,
    pub quota_mood: String,
    pub reset_soon: bool,
    pub is_sulking: bool,
    pub is_late_night: bool,
    pub is_talking: bool,
    pub outfit_winter: bool,
    #[allow(dead_code)]
    pub time_slot: String,
    #[allow(dead_code)]
    pub festival: String,
    pub side_peek_cursor_near: bool,
    pub farewell_progress: Option<f32>,
}

#[derive(Debug, Clone)]
struct AlphaGrid {
    grid: Vec<u8>,
    w: usize,
    h: usize,
    step: u32,
}

impl AlphaGrid {
    fn from_rgba(w_img: u32, h_img: u32, rgba: &[u8]) -> Self {
        let step = 4u32;
        let w = (w_img.div_ceil(step)).max(1) as usize;
        let h = (h_img.div_ceil(step)).max(1) as usize;
        let mut grid = vec![0u8; w * h];
        for gy in 0..h {
            for gx in 0..w {
                let mut max_a = 0u8;
                let y0 = gy as u32 * step;
                let x0 = gx as u32 * step;
                for dy in 0..step {
                    let sy = (y0 + dy).min(h_img.saturating_sub(1));
                    for dx in 0..step {
                        let sx = (x0 + dx).min(w_img.saturating_sub(1));
                        let a = rgba[((sy * w_img + sx) * 4 + 3) as usize];
                        if a > max_a {
                            max_a = a;
                        }
                    }
                }
                grid[gy * w + gx] = max_a;
            }
        }
        Self { grid, w, h, step }
    }

    fn alpha_at(&self, x: f32, y: f32) -> u8 {
        if x < 0.0 || y < 0.0 {
            return 0;
        }
        let gx = (x / self.step as f32).floor() as usize;
        let gy = (y / self.step as f32).floor() as usize;
        if gx >= self.w || gy >= self.h {
            return 0;
        }
        self.grid[gy * self.w + gx]
    }

    fn cell_visible(&self, x: f32, y: f32, cell_size: f32) -> bool {
        let mut py = y - 2.0;
        while py <= y + cell_size + 2.0 {
            let mut px = x - 2.0;
            while px <= x + cell_size + 2.0 {
                if self.alpha_at(px, py) > 0 {
                    return true;
                }
                px += 4.0;
            }
            py += 4.0;
        }
        false
    }
}

#[derive(Debug, Clone)]
struct MeshLandmarks {
    mx: f32,
    my: f32,
    gap: f32,
    neck: [f32; 2],
    crown: [f32; 2],
    ear_l: Option<[f32; 2]>,
    ear_r: Option<[f32; 2]>,
    ear_pivot_l: Option<[f32; 2]>,
    ear_pivot_r: Option<[f32; 2]>,
    ahoge: Option<[f32; 2]>,
    ahoge_root: Option<[f32; 2]>,
}

#[derive(Debug, Clone)]
struct MeshWeights {
    head: Vec<f32>,
    face: Vec<f32>,
    back: Vec<f32>,
    ear_l: Vec<f32>,
    ear_r: Vec<f32>,
    ahoge: Vec<f32>,
    hair_l: Vec<f32>,
    hair_r: Vec<f32>,
    skirt: Vec<f32>,
    leg_l: Vec<f32>,
    leg_r: Vec<f32>,
    chest: Vec<f32>,
    spine: Vec<f32>,
}

#[derive(Debug, Clone)]
struct TailLayerMesh {
    tex_key: String,
    rest: Vec<[f32; 2]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    along: Vec<f32>,
    root: [f32; 2],
    rect: [u32; 4],
    alpha: AlphaGrid,
}

#[derive(Debug, Clone)]
struct BlinkOverlayMesh {
    tex_key: String,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct BuiltMeshPose {
    #[allow(dead_code)]
    pub cache_key: String,
    pub body_tex_key: String,
    #[allow(dead_code)]
    pub width: u32,
    pub height: u32,
    pub offset_x: f32,
    alpha: AlphaGrid,
    rest: Vec<[f32; 2]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    landmarks: MeshLandmarks,
    weights: MeshWeights,
    blink: Option<BlinkOverlayMesh>,
    tail: Option<TailLayerMesh>,
}

pub struct MeshRigAssets {
    source: PackSource,
    pub config: MeshRigConfig,
    pub default_poses: HashMap<String, MeshPoseInfo>,
    pub winter_poses: HashMap<String, MeshPoseInfo>,
    cache: HashMap<String, BuiltMeshPose>,
    lru: VecDeque<String>,
    pending_uploads: Vec<MeshTextureUpload>,
    pending_evictions: Vec<String>,
    clone_tex_key: Option<String>,
    clone_loaded: bool,
    clone_winter: bool,
}

impl MeshRigAssets {
    pub fn load(source: &PackSource, config: MeshRigConfig) -> Result<Self, String> {
        let raw_default = source.read_to_string(&config.rig_json)?;
        let default_poses: HashMap<String, MeshPoseInfo> = serde_json::from_str(&raw_default)
            .map_err(|e| format!("parse {}: {e}", config.rig_json))?;
        let winter_poses = if let Some(wr) = &config.winter_rig_json {
            if source.exists(wr) {
                let raw_w = source.read_to_string(wr)?;
                serde_json::from_str(&raw_w).map_err(|e| format!("parse {wr}: {e}"))?
            } else {
                HashMap::new()
            }
        } else {
            HashMap::new()
        };

        let mut assets = Self {
            source: source.clone(),
            config,
            default_poses,
            winter_poses,
            cache: HashMap::new(),
            lru: VecDeque::new(),
            pending_uploads: Vec::new(),
            pending_evictions: Vec::new(),
            clone_tex_key: None,
            clone_loaded: false,
            clone_winter: false,
        };
        // Preload idle so the very first frame renders immediately with zero flicker
        let _ = assets.ensure_pose("idle", false)?;
        Ok(assets)
    }

    pub fn resolve_pose(&self, pose_name: &str, winter_active: bool) -> Option<(String, String, String, MeshPoseInfo)> {
        if winter_active && !self.winter_poses.is_empty() {
            if let Some(entry) = self.winter_poses.get(pose_name) {
                let is_fest_alias = entry.alias.is_some() && pose_name.starts_with("fest_");
                if !is_fest_alias {
                    let target = entry.alias.as_deref().unwrap_or(pose_name);
                    let info = self.winter_poses.get(target).unwrap_or(entry).clone();
                    let prefix = self
                        .config
                        .winter_art_prefix
                        .as_deref()
                        .unwrap_or("art/winter/")
                        .to_string();
                    return Some((format!("winter:{pose_name}"), prefix, target.to_string(), info));
                }
            }
        }
        let info = self.default_poses.get(pose_name)?.clone();
        let target = info.alias.as_deref().unwrap_or(pose_name);
        let resolved_info = self.default_poses.get(target).unwrap_or(&info).clone();
        Some((
            pose_name.to_string(),
            self.config.art_prefix.clone(),
            target.to_string(),
            resolved_info,
        ))
    }

    pub fn ensure_pose(&mut self, pose_name: &str, winter_active: bool) -> Result<Option<String>, String> {
        let Some((cache_key, prefix, art_name, info)) = self.resolve_pose(pose_name, winter_active) else {
            if pose_name != "idle" {
                return self.ensure_pose("idle", winter_active);
            }
            return Ok(None);
        };

        if self.cache.contains_key(&cache_key) {
            self.touch_lru(&cache_key);
            return Ok(Some(cache_key));
        }

        let base_rel = format!("{prefix}{art_name}.webp");
        let base_img = self.source.load_rgba_image(&base_rel)?;
        let (width, height) = base_img.dimensions();

        let blink_img = if info.blink.is_some() {
            let rel = format!("{prefix}blink/{art_name}.webp");
            if self.source.exists(&rel) {
                self.source.load_rgba_image(&rel).ok()
            } else {
                None
            }
        } else {
            None
        };

        let (tail_img, cut_img, under_img) = if info.tail_rect.is_some() && info.tail.is_some() {
            let tail_rel = format!("{prefix}tail/{art_name}.webp");
            let cut_rel = format!("{prefix}cut/{art_name}.webp");
            let under_rel = format!("{prefix}under/{art_name}.webp");
            let t = self.source.load_rgba_image(&tail_rel).ok();
            let c = self.source.load_rgba_image(&cut_rel).ok();
            let u = self.source.load_rgba_image(&under_rel).ok();
            (t, c, u)
        } else {
            (None, None, None)
        };

        // Composite body premultiplied RGBA (erase tail cut silhouette + paint under patch inside tailRect)
        let body_premul = composite_body_premul(
            &base_img,
            if tail_img.is_some() { cut_img.as_ref() } else { None },
            if tail_img.is_some() { under_img.as_ref() } else { None },
            info.tail_rect,
        );
        let alpha = AlphaGrid::from_rgba(width, height, base_img.as_raw());
        let body_tex_key = format!("mesh:body:{cache_key}");
        self.pending_uploads.push(MeshTextureUpload {
            key: body_tex_key.clone(),
            width,
            height,
            rgba_premul: body_premul,
        });

        let offset_x = offset_for_pose(pose_name, &info, width, self.config.stage_w * 0.5);
        let (rest, uvs, indices, cell_records) = build_body_grid(&alpha, width, height);

        let blink = if let (Some(bi), Some(bpos)) = (blink_img, info.blink) {
            let (bw, bh) = bi.dimensions();
            let mut buvs = Vec::with_capacity(rest.len());
            for &[rx, ry] in &rest {
                buvs.push([(rx - bpos[0]) / bw.max(1) as f32, (ry - bpos[1]) / bh.max(1) as f32]);
            }
            let mut bindices = Vec::new();
            for &(a, b, d, e, cx, cy) in &cell_records {
                if cx + CELL > bpos[0]
                    && cx < bpos[0] + bw as f32
                    && cy + CELL > bpos[1]
                    && cy < bpos[1] + bh as f32
                {
                    bindices.extend_from_slice(&[a, b, d, b, e, d]);
                }
            }
            let bkey = format!("mesh:blink:{cache_key}");
            self.pending_uploads.push(MeshTextureUpload {
                key: bkey.clone(),
                width: bw,
                height: bh,
                rgba_premul: premul_rgba_image(&bi),
            });
            Some(BlinkOverlayMesh {
                tex_key: bkey,
                uvs: buvs,
                indices: bindices,
            })
        } else {
            None
        };

        let tail = if let (Some(ti), Some(tpts), Some(rect)) = (tail_img, info.tail.as_deref(), info.tail_rect) {
            if let Some(root_pt) = tpts.first().copied() {
                let tkey = format!("mesh:tail:{cache_key}");
                if let Some(layer) = build_tail_layer(&ti, rect, root_pt, tkey.clone()) {
                    self.pending_uploads.push(MeshTextureUpload {
                        key: tkey,
                        width: ti.width(),
                        height: ti.height(),
                        rgba_premul: premul_rgba_image(&ti),
                    });
                    Some(layer)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let landmarks = build_landmarks(&info, width);
        let weights = bind_weights(&rest, &landmarks);

        let built = BuiltMeshPose {
            cache_key: cache_key.clone(),
            body_tex_key,
            width,
            height,
            offset_x,
            alpha,
            rest,
            uvs,
            indices,
            landmarks,
            weights,
            blink,
            tail,
        };
        self.cache.insert(cache_key.clone(), built);
        self.touch_lru(&cache_key);
        Ok(Some(cache_key))
    }

    pub fn ensure_clone_texture(&mut self, winter_active: bool) -> Option<String> {
        if self.clone_loaded && self.clone_winter == winter_active {
            return self.clone_tex_key.clone();
        }
        let (_, prefix, art_name, _) = self.resolve_pose("idle", winter_active)?;
        let rel = format!("{prefix}{art_name}.webp");
        let img = self.source.load_rgba_image(&rel).ok()?;
        let resized = image::imageops::resize(&img, 180, 208, image::imageops::FilterType::Lanczos3);
        let key = if winter_active {
            "mesh:clone:winter".to_string()
        } else {
            "mesh:clone:default".to_string()
        };
        if let Some(old) = self.clone_tex_key.replace(key.clone()) {
            if old != key {
                self.pending_evictions.push(old);
            }
        }
        self.pending_uploads.push(MeshTextureUpload {
            key: key.clone(),
            width: resized.width(),
            height: resized.height(),
            rgba_premul: premul_rgba_image(&resized),
        });
        self.clone_loaded = true;
        self.clone_winter = winter_active;
        Some(key)
    }

    pub fn get_pose(&self, key: &str) -> Option<&BuiltMeshPose> {
        self.cache.get(key)
    }

    pub fn take_gpu_sync(&mut self) -> (Vec<MeshTextureUpload>, Vec<String>) {
        (
            std::mem::take(&mut self.pending_uploads),
            std::mem::take(&mut self.pending_evictions),
        )
    }

    #[allow(dead_code)]
    pub fn drain_all_uploads_for_gpu_reload(&mut self) {
        self.cache.clear();
        self.lru.clear();
        self.pending_uploads.clear();
        self.pending_evictions.clear();
        self.clone_loaded = false;
        self.clone_tex_key = None;
    }

    pub fn evict_unused(&mut self, keep_a: Option<&str>, keep_b: Option<&str>) {
        while self.lru.len() > MAX_CACHED_POSES {
            let candidate_pos = self.lru.iter().position(|k| {
                Some(k.as_str()) != keep_a && Some(k.as_str()) != keep_b
            });
            let Some(pos) = candidate_pos else {
                break;
            };
            let key = self.lru.remove(pos).unwrap();
            if let Some(removed) = self.cache.remove(&key) {
                self.pending_evictions.push(removed.body_tex_key);
                if let Some(b) = removed.blink {
                    self.pending_evictions.push(b.tex_key);
                }
                if let Some(t) = removed.tail {
                    self.pending_evictions.push(t.tex_key);
                }
            }
        }
    }

    pub fn load_preview_image(&self, pose_name: &str, winter_active: bool) -> Result<RgbaImage, String> {
        let (_, prefix, art_name, _) = self
            .resolve_pose(pose_name, winter_active)
            .ok_or_else(|| format!("missing mesh pose '{pose_name}'"))?;
        self.source.load_rgba_image(&format!("{prefix}{art_name}.webp"))
    }

    fn touch_lru(&mut self, key: &str) {
        if let Some(pos) = self.lru.iter().position(|k| k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key.to_string());
    }
}

fn premul_rgba_image(img: &RgbaImage) -> Vec<u8> {
    let raw = img.as_raw();
    let mut out = Vec::with_capacity(raw.len());
    for px in raw.chunks_exact(4) {
        let a = px[3] as u16;
        out.push(((px[0] as u16 * a + 127) / 255) as u8);
        out.push(((px[1] as u16 * a + 127) / 255) as u8);
        out.push(((px[2] as u16 * a + 127) / 255) as u8);
        out.push(px[3]);
    }
    out
}

fn composite_body_premul(
    base: &RgbaImage,
    cut: Option<&RgbaImage>,
    under: Option<&RgbaImage>,
    tail_rect: Option<[u32; 4]>,
) -> Vec<u8> {
    let (w, h) = base.dimensions();
    let mut out = premul_rgba_image(base);
    let (Some(rect), true) = (tail_rect, cut.is_some() || under.is_some()) else {
        return out;
    };
    let [rx, ry, rw, rh] = rect;
    for ly in 0..rh {
        let dy = ry + ly;
        if dy >= h {
            break;
        }
        for lx in 0..rw {
            let dx = rx + lx;
            if dx >= w {
                break;
            }
            let idx = ((dy * w + dx) * 4) as usize;
            let mut dr = out[idx] as f32 / 255.0;
            let mut dg = out[idx + 1] as f32 / 255.0;
            let mut db = out[idx + 2] as f32 / 255.0;
            let mut da = out[idx + 3] as f32 / 255.0;

            if let Some(cut_img) = cut {
                if lx < cut_img.width() && ly < cut_img.height() {
                    let ca = cut_img.get_pixel(lx, ly)[3] as f32 / 255.0;
                    let keep = 1.0 - ca;
                    dr *= keep;
                    dg *= keep;
                    db *= keep;
                    da *= keep;
                }
            }

            if let Some(under_img) = under {
                if lx < under_img.width() && ly < under_img.height() {
                    let up = under_img.get_pixel(lx, ly);
                    let ua = up[3] as f32 / 255.0;
                    if ua > 0.0 {
                        let inv = 1.0 - ua;
                        let ur = (up[0] as f32 / 255.0) * ua;
                        let ug = (up[1] as f32 / 255.0) * ua;
                        let ub = (up[2] as f32 / 255.0) * ua;
                        dr = ur + dr * inv;
                        dg = ug + dg * inv;
                        db = ub + db * inv;
                        da = ua + da * inv;
                    }
                }
            }

            out[idx] = (dr * 255.0).round().clamp(0.0, 255.0) as u8;
            out[idx + 1] = (dg * 255.0).round().clamp(0.0, 255.0) as u8;
            out[idx + 2] = (db * 255.0).round().clamp(0.0, 255.0) as u8;
            out[idx + 3] = (da * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn offset_for_pose(name: &str, info: &MeshPoseInfo, width: u32, stage_cx: f32) -> f32 {
    if name.starts_with("edge_left") {
        return stage_cx;
    }
    if name.starts_with("edge_right") {
        return stage_cx - info.size.map(|s| s[0]).unwrap_or(width) as f32;
    }
    let mid = info
        .eyes
        .map(|e| (e[0][0] + e[1][0]) * 0.5)
        .unwrap_or(width as f32 * 0.5);
    stage_cx - mid
}

fn build_body_grid(
    alpha: &AlphaGrid,
    width: u32,
    height: u32,
) -> (
    Vec<[f32; 2]>,
    Vec<[f32; 2]>,
    Vec<u32>,
    Vec<(u32, u32, u32, u32, f32, f32)>,
) {
    let cols = (width as f32 / CELL).ceil() as usize + 1;
    let rows = (height as f32 / CELL).ceil() as usize + 1;
    let mut used = vec![-1i32; cols * rows];
    let mut rest = Vec::new();
    let mut indices = Vec::new();
    let mut cell_records = Vec::new();

    let mut get_vert = |c: usize, r: usize| -> u32 {
        let key = r * cols + c;
        if used[key] < 0 {
            used[key] = rest.len() as i32;
            rest.push([
                (c as f32 * CELL).min(width as f32),
                (r as f32 * CELL).min(height as f32),
            ]);
        }
        used[key] as u32
    };

    for r in 0..rows.saturating_sub(1) {
        for c in 0..cols.saturating_sub(1) {
            let x = c as f32 * CELL;
            let y = r as f32 * CELL;
            if !alpha.cell_visible(x, y, CELL) {
                continue;
            }
            let a = get_vert(c, r);
            let b = get_vert(c + 1, r);
            let d = get_vert(c, r + 1);
            let e = get_vert(c + 1, r + 1);
            indices.extend_from_slice(&[a, b, d, b, e, d]);
            cell_records.push((a, b, d, e, x, y));
        }
    }

    let inv_w = 1.0 / width.max(1) as f32;
    let inv_h = 1.0 / height.max(1) as f32;
    let uvs = rest.iter().map(|&[x, y]| [x * inv_w, y * inv_h]).collect();
    (rest, uvs, indices, cell_records)
}

fn build_tail_layer(
    tail_img: &RgbaImage,
    rect: [u32; 4],
    root_pt: [f32; 2],
    tex_key: String,
) -> Option<TailLayerMesh> {
    let [x0, y0, rw, rh] = rect;
    let w = rw.max(1) as f32;
    let h = rh.max(1) as f32;
    let alpha = AlphaGrid::from_rgba(tail_img.width(), tail_img.height(), tail_img.as_raw());
    let cols = (w / TAIL_STEP).ceil() as usize + 1;
    let rows = (h / TAIL_STEP).ceil() as usize + 1;
    let mut used = vec![-1i32; cols * rows];
    let mut local_pts: Vec<[f32; 2]> = Vec::new();
    let mut indices = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();

    let mut get_vert = |c: usize, r: usize| -> usize {
        let key = r * cols + c;
        if used[key] < 0 {
            used[key] = local_pts.len() as i32;
            local_pts.push([
                (c as f32 * TAIL_STEP).min(w),
                (r as f32 * TAIL_STEP).min(h),
            ]);
        }
        used[key] as usize
    };

    for r in 0..rows.saturating_sub(1) {
        for c in 0..cols.saturating_sub(1) {
            let x = c as f32 * TAIL_STEP;
            let y = r as f32 * TAIL_STEP;
            if !alpha.cell_visible(x, y, TAIL_STEP) {
                continue;
            }
            let a = get_vert(c, r);
            let b = get_vert(c + 1, r);
            let d = get_vert(c, r + 1);
            let e = get_vert(c + 1, r + 1);
            indices.extend_from_slice(&[a as u32, b as u32, d as u32, b as u32, e as u32, d as u32]);
            edges.push((a, b));
            edges.push((a, d));
            edges.push((b, e));
            edges.push((d, e));
        }
    }

    let n = local_pts.len();
    if n == 0 {
        return None;
    }

    let mut rest = Vec::with_capacity(n);
    let mut uvs = Vec::with_capacity(n);
    for &[lx, ly] in &local_pts {
        rest.push([lx + x0 as f32, ly + y0 as f32]);
        uvs.push([lx / w, ly / h]);
    }

    let mut start = 0usize;
    let mut best = f32::INFINITY;
    for (i, &[rx, ry]) in rest.iter().enumerate() {
        let d = (rx - root_pt[0]).hypot(ry - root_pt[1]);
        if d < best {
            best = d;
            start = i;
        }
    }

    let mut links = vec![Vec::new(); n];
    for (a, b) in edges {
        links[a].push(b);
        links[b].push(a);
    }

    let mut walked = vec![f32::INFINITY; n];
    let mut queue = VecDeque::new();
    walked[start] = 0.0;
    queue.push_back(start);
    while let Some(i) = queue.pop_front() {
        for &j in &links[i] {
            if walked[j].is_infinite() {
                walked[j] = walked[i] + TAIL_STEP;
                queue.push_back(j);
            }
        }
    }
    let longest = walked
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(1.0f32, f32::max);
    let along = walked
        .into_iter()
        .map(|v| if v.is_finite() { v / longest } else { 1.0 })
        .collect();

    Some(TailLayerMesh {
        tex_key,
        root: rest[start],
        rest,
        uvs,
        indices,
        along,
        rect,
        alpha,
    })
}

fn build_landmarks(info: &MeshPoseInfo, width: u32) -> MeshLandmarks {
    let eyes = info
        .eyes
        .unwrap_or([[width as f32 * 0.5 - 50.0, 240.0], [width as f32 * 0.5 + 50.0, 240.0]]);
    let mx = (eyes[0][0] + eyes[1][0]) * 0.5;
    let my = (eyes[0][1] + eyes[1][1]) * 0.5;
    let gap = (eyes[1][0] - eyes[0][0])
        .hypot(eyes[1][1] - eyes[0][1])
        .max(50.0);
    let ux = (eyes[1][0] - eyes[0][0]) / gap;
    let uy = (eyes[1][1] - eyes[0][1]) / gap;
    let neck = [mx - uy * gap * 0.78, my + ux * gap * 0.78];
    let crown = [mx + uy * gap * 0.5, my - ux * gap * 0.5];
    let ear_pivot = |tip: Option<[f32; 2]>| {
        tip.map(|t| [t[0] + (crown[0] - t[0]) * 0.44, t[1] + (crown[1] - t[1]) * 0.44])
    };
    let ahoge_root = info.ahoge.map(|a| [a[0], a[1] + 58.0]);

    MeshLandmarks {
        mx,
        my,
        gap,
        neck,
        crown,
        ear_l: info.ear_l,
        ear_r: info.ear_r,
        ear_pivot_l: ear_pivot(info.ear_l),
        ear_pivot_r: ear_pivot(info.ear_r),
        ahoge: info.ahoge,
        ahoge_root,
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn gauss(x: f32, y: f32, cx: f32, cy: f32, sx: f32, sy: f32) -> f32 {
    let dx = (x - cx) / sx.max(1e-4);
    let dy = (y - cy) / sy.max(1e-4);
    (-0.5 * (dx * dx + dy * dy)).exp()
}

fn axis_weight(x: f32, y: f32, px: f32, py: f32, tx: f32, ty: f32, near: f32, far: f32, half: f32) -> f32 {
    let dx = tx - px;
    let dy = ty - py;
    let len = dx.hypot(dy).max(1.0);
    let ax = dx / len;
    let ay = dy / len;
    let qx = x - px;
    let qy = y - py;
    let t = (qx * ax + qy * ay) / len;
    let perp = (qx * -ay + qy * ax).abs();
    smoothstep(near, far, t) * smoothstep(half * 1.35, half, perp)
}

fn bind_weights(rest: &[[f32; 2]], l: &MeshLandmarks) -> MeshWeights {
    let n = rest.len();
    let mut w = MeshWeights {
        head: vec![0.0; n],
        face: vec![0.0; n],
        back: vec![0.0; n],
        ear_l: vec![0.0; n],
        ear_r: vec![0.0; n],
        ahoge: vec![0.0; n],
        hair_l: vec![0.0; n],
        hair_r: vec![0.0; n],
        skirt: vec![0.0; n],
        leg_l: vec![0.0; n],
        leg_r: vec![0.0; n],
        chest: vec![0.0; n],
        spine: vec![0.0; n],
    };

    for (i, &[x, y]) in rest.iter().enumerate() {
        w.head[i] = 1.0 - smoothstep(l.neck[1] - 22.0, l.neck[1] + 23.0 + 0.22 * (x - l.neck[0]).abs(), y);
        w.face[i] = gauss(x, y, l.mx, l.my + l.gap * 0.1, l.gap, l.gap * 0.66);
        w.back[i] = smoothstep(
            l.gap * 1.25,
            l.gap * 1.95,
            (x - l.crown[0]).hypot(y - l.crown[1]),
        ) * smoothstep(l.neck[1] + 8.0, l.neck[1] - 85.0, y);

        if let (Some(tip), Some(piv)) = (l.ear_l, l.ear_pivot_l) {
            w.ear_l[i] = axis_weight(x, y, piv[0], piv[1], tip[0], tip[1], -0.1, 0.55, l.gap * 0.48);
        }
        if let (Some(tip), Some(piv)) = (l.ear_r, l.ear_pivot_r) {
            w.ear_r[i] = axis_weight(x, y, piv[0], piv[1], tip[0], tip[1], -0.1, 0.55, l.gap * 0.48);
        }
        if let (Some(a), Some(ar)) = (l.ahoge, l.ahoge_root) {
            if y < ar[1] + 2.0 && (x - a[0]).abs() < 56.0 {
                w.ahoge[i] = smoothstep(4.0, 60.0, (x - ar[0]).hypot(y - ar[1]));
            }
        }
        let torso = gauss(x, y, l.mx, l.neck[1] + 100.0, l.gap * 0.95, l.gap * 1.1);
        w.hair_l[i] = smoothstep(l.neck[1] - 115.0, l.neck[1] + 85.0, y)
            * smoothstep(l.mx - l.gap * 0.42, l.mx - l.gap * 1.2, x)
            * (1.0 - torso)
            * smoothstep(560.0, 500.0, y);
        w.hair_r[i] = smoothstep(l.neck[1] - 115.0, l.neck[1] + 85.0, y)
            * smoothstep(l.mx + l.gap * 0.42, l.mx + l.gap * 1.2, x)
            * (1.0 - torso)
            * smoothstep(560.0, 500.0, y);
        w.skirt[i] = smoothstep(430.0, 515.0, y) * smoothstep(575.0, 530.0, y);
        let legs = smoothstep(505.0, 600.0, y);
        if x < l.mx {
            w.leg_l[i] = legs;
        } else {
            w.leg_r[i] = legs;
        }
        w.chest[i] = gauss(x, y, l.mx, l.neck[1] + 65.0, l.gap * 0.8, l.gap * 0.52);
        w.spine[i] = smoothstep(495.0, 360.0, y);
    }
    w
}

#[derive(Debug, Clone, Copy)]
struct PoseParams {
    rot: f32,
    squash: f32,
    bob: f32,
    shift_x: f32,
    shift_y: f32,
    lean: f32,
    head: f32,
    nod: f32,
    look_x: f32,
    look_y: f32,
    ear_l: f32,
    ear_r: f32,
    ahoge: f32,
    hair_sway_l: f32,
    hair_sway_r: f32,
    hair_wave: f32,
    hair_lift: f32,
    tail_base: f32,
    tail_amp: f32,
    tail_freq: f32,
    tail_spring: f32,
    tail_phase: f32,
    kick: f32,
    skirt: f32,
    breath: f32,
    opacity: f32,
}

impl Default for PoseParams {
    fn default() -> Self {
        Self {
            rot: 0.0,
            squash: 0.0,
            bob: 0.0,
            shift_x: 0.0,
            shift_y: 0.0,
            lean: 0.0,
            head: 0.0,
            nod: 0.0,
            look_x: 0.0,
            look_y: 0.0,
            ear_l: 0.0,
            ear_r: 0.0,
            ahoge: 0.0,
            hair_sway_l: 0.0,
            hair_sway_r: 0.0,
            hair_wave: 2.2,
            hair_lift: 0.2,
            tail_base: 0.0,
            tail_amp: 0.1,
            tail_freq: 0.55,
            tail_spring: 0.0,
            tail_phase: 0.0,
            kick: 0.0,
            skirt: 0.0,
            breath: 1.0,
            opacity: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct StateBehavior {
    poses: &'static [&'static str],
    swap_secs: f32,
    float: f32,
    hair_lift: Option<f32>,
    hair_wave: Option<f32>,
    tail_base: f32,
    tail_amp: f32,
    tail_freq: f32,
    kick: Option<f32>,
    breath: f32,
    rot: f32,
    head: f32,
    ear_l: f32,
    ear_r: f32,
    ahoge: f32,
    look_y: f32,
    bounce: f32,
    bounce_rate: f32,
    squeeze: f32,
    sway: f32,
    nod_rate: f32,
    nod_size: f32,
    look_sweep: f32,
    wobble: f32,
    shake: f32,
    no_blink: bool,
    no_fidget: bool,
}

impl Default for StateBehavior {
    fn default() -> Self {
        Self {
            poses: &["idle"],
            swap_secs: 30.0,
            float: 0.3,
            hair_lift: None,
            hair_wave: None,
            tail_base: 0.0,
            tail_amp: 0.1,
            tail_freq: 0.55,
            kick: None,
            breath: 1.0,
            rot: 0.0,
            head: 0.0,
            ear_l: 0.0,
            ear_r: 0.0,
            ahoge: 0.0,
            look_y: 0.0,
            bounce: 0.0,
            bounce_rate: 0.0,
            squeeze: 0.0,
            sway: 0.0,
            nod_rate: 0.0,
            nod_size: 0.0,
            look_sweep: 0.0,
            wobble: 0.0,
            shake: 0.0,
            no_blink: false,
            no_fidget: false,
        }
    }
}

fn state_behavior(name: &str) -> StateBehavior {
    match name {
        "idle" => StateBehavior { poses: &["idle", "idle-2", "idle-3"], swap_secs: 34.0, float: 0.45, ..Default::default() },
        "listening" => StateBehavior { poses: &["listening"], look_y: 0.4, tail_amp: 0.18, tail_freq: 0.95, ear_l: -0.06, ear_r: 0.06, float: 0.35, ..Default::default() },
        "thinking" => StateBehavior { poses: &["thinking"], tail_amp: 0.09, tail_freq: 0.4, float: 0.35, head: -0.015, sway: 0.012, ..Default::default() },
        "deepthink" => StateBehavior { poses: &["thinking"], tail_amp: 0.06, tail_freq: 0.3, float: 0.15, sway: 0.03, breath: 0.7, ..Default::default() },
        "reading" => StateBehavior { poses: &["reading"], tail_amp: 0.09, float: 0.25, nod_rate: 0.32, nod_size: 1.8, ..Default::default() },
        "writing" => StateBehavior { poses: &["writing"], tail_amp: 0.18, tail_freq: 1.0, float: 0.2, nod_rate: 1.4, nod_size: 1.5, ..Default::default() },
        "running" => StateBehavior { poses: &["running"], tail_amp: 0.26, tail_freq: 1.5, float: 0.2, bounce: 7.0, bounce_rate: 3.2, ..Default::default() },
        "searching" => StateBehavior { poses: &["searching"], tail_amp: 0.18, tail_freq: 0.9, float: 0.3, sway: 0.03, look_sweep: 0.7, ..Default::default() },
        "drawing" => StateBehavior { poses: &["drawing"], tail_amp: 0.24, tail_freq: 1.2, float: 0.3, sway: 0.022, ..Default::default() },
        "delegating" => StateBehavior { poses: &["delegating"], tail_amp: 0.22, tail_freq: 1.0, float: 0.45, ..Default::default() },
        "compacting" => StateBehavior { poses: &["compact"], tail_amp: 0.08, float: 0.0, squeeze: 0.02, ..Default::default() },
        "asking" => StateBehavior { poses: &["asking"], tail_amp: 0.3, tail_freq: 1.5, float: 0.3, bounce: 5.0, bounce_rate: 2.4, ear_l: -0.08, ear_r: 0.08, ..Default::default() },
        "busy" => StateBehavior { poses: &["busy_left", "busy_right"], swap_secs: 3.6, tail_amp: 0.26, tail_freq: 1.4, float: 0.15, ..Default::default() },
        "swamped" => StateBehavior { poses: &["swamped_left", "swamped_right"], swap_secs: 1.5, tail_amp: 0.44, tail_freq: 2.1, wobble: 0.04, float: 0.1, ..Default::default() },
        "tired" => StateBehavior { poses: &["tired"], hair_lift: Some(0.0), tail_amp: 0.05, tail_freq: 0.28, float: 0.05, ahoge: 0.26, ear_l: 0.1, ear_r: -0.1, breath: 0.8, ..Default::default() },
        "exhausted" => StateBehavior { poses: &["tired"], rot: 0.2, hair_lift: Some(0.5), hair_wave: Some(1.2), tail_base: 0.2, tail_amp: 0.02, tail_freq: 0.16, float: 0.75, ahoge: 0.6, ear_l: 0.22, ear_r: -0.22, breath: 0.5, ..Default::default() },
        "resetSoon" => StateBehavior { poses: &["forgiven"], tail_amp: 0.36, tail_freq: 1.5, float: 0.45, bounce: 4.0, bounce_rate: 2.2, ..Default::default() },
        "sleeping" => StateBehavior { poses: &["sleeping"], float: 0.8, hair_wave: Some(1.3), tail_amp: 0.04, tail_freq: 0.14, breath: 2.1, rot: 0.03, no_blink: true, no_fidget: true, ..Default::default() },
        "dragged" => StateBehavior { poses: &["surprised"], kick: Some(5.0), hair_wave: Some(3.0), tail_amp: 0.22, tail_freq: 1.1, float: 0.0, no_fidget: true, ..Default::default() },
        "dizzy" => StateBehavior { poses: &["dizzy"], wobble: 0.12, float: 0.1, tail_amp: 0.2, tail_freq: 1.0, ..Default::default() },
        "petted" => StateBehavior { poses: &["pat"], tail_amp: 0.3, tail_freq: 0.6, float: 0.4, nod_rate: 1.1, nod_size: 2.2, ear_l: 0.1, ear_r: -0.1, ..Default::default() },
        "coaxed" => StateBehavior { poses: &["coaxed"], tail_amp: 0.24, tail_freq: 0.7, float: 0.35, ..Default::default() },
        "annoyed" => StateBehavior { poses: &["annoyed"], tail_amp: 0.3, tail_freq: 1.9, float: 0.12, ..Default::default() },
        "puffed" => StateBehavior { poses: &["puffed"], tail_amp: 0.46, tail_freq: 2.4, float: 0.08, squeeze: 0.012, ..Default::default() },
        "redhot" => StateBehavior { poses: &["redhot"], tail_amp: 0.6, tail_freq: 3.0, float: 0.05, shake: 2.4, ..Default::default() },
        "sulk" => StateBehavior { poses: &["sulk"], tail_amp: 0.14, tail_freq: 0.66, float: 0.03, no_fidget: true, ..Default::default() },
        "forgiven" => StateBehavior { poses: &["forgiven"], tail_amp: 0.3, tail_freq: 0.9, float: 0.4, ..Default::default() },
        "happy" => StateBehavior { poses: &["happy"], tail_amp: 0.34, tail_freq: 1.3, float: 0.45, ..Default::default() },
        "proud" => StateBehavior { poses: &["proud"], tail_amp: 0.3, tail_freq: 1.1, float: 0.5, ..Default::default() },
        "oops" => StateBehavior { poses: &["oops"], tail_amp: 0.2, tail_freq: 1.4, float: 0.1, ..Default::default() },
        "surprised" => StateBehavior { poses: &["surprised"], tail_amp: 0.34, tail_freq: 1.6, float: 0.2, ..Default::default() },
        "hum" => StateBehavior { poses: &["hum"], tail_amp: 0.18, tail_freq: 0.6, float: 0.5, nod_rate: 0.9, nod_size: 2.4, sway: 0.025, ..Default::default() },
        "float" => StateBehavior { poses: &["float"], float: 1.0, hair_lift: Some(0.3), hair_wave: Some(3.4), kick: Some(2.4), rot: -0.04, tail_base: -0.1, tail_amp: 0.14, tail_freq: 0.4, ..Default::default() },
        "stretch" => StateBehavior { poses: &["stretch"], tail_amp: 0.2, float: 0.3, squeeze: -0.03, ..Default::default() },
        "yawn" => StateBehavior { poses: &["yawn"], tail_amp: 0.06, tail_freq: 0.3, float: 0.2, ..Default::default() },
        "gift" => StateBehavior { poses: &["update"], tail_amp: 0.34, tail_freq: 1.4, float: 0.45, bounce: 8.0, bounce_rate: 2.4, ..Default::default() },
        "bye" => StateBehavior { poses: &["bye"], tail_amp: 0.2, float: 0.3, ..Default::default() },
        "side_peek_left" => StateBehavior { poses: &["edge_right"], tail_amp: 0.22, tail_freq: 0.75, float: 0.0, sway: 0.014, no_fidget: true, ..Default::default() },
        "side_peek_left_found" => StateBehavior { poses: &["edge_right_peek"], tail_amp: 0.36, tail_freq: 1.5, float: 0.0, ear_l: 0.14, ear_r: -0.14, no_fidget: true, ..Default::default() },
        "side_peek_right" => StateBehavior { poses: &["edge_left"], tail_amp: 0.22, tail_freq: 0.75, float: 0.0, sway: 0.014, no_fidget: true, ..Default::default() },
        "side_peek_right_found" => StateBehavior { poses: &["edge_left_peek"], tail_amp: 0.36, tail_freq: 1.5, float: 0.0, ear_l: 0.14, ear_r: -0.14, no_fidget: true, ..Default::default() },
        "greet_morning" => StateBehavior { poses: &["greet_morning"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "greet_noon" => StateBehavior { poses: &["greet_noon"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "greet_afternoon" => StateBehavior { poses: &["greet_afternoon"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "greet_evening" => StateBehavior { poses: &["greet_evening"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "greet_night" => StateBehavior { poses: &["greet_night"], tail_amp: 0.2, tail_freq: 0.7, float: 0.35, ..Default::default() },
        "greet_dawn" => StateBehavior { poses: &["greet_dawn"], tail_amp: 0.14, tail_freq: 0.5, float: 0.25, ..Default::default() },
        "fest_halloween" => StateBehavior { poses: &["fest_halloween"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_christmas" => StateBehavior { poses: &["fest_christmas"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_newyear" => StateBehavior { poses: &["fest_newyear"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_spring" => StateBehavior { poses: &["fest_spring"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_lantern" => StateBehavior { poses: &["fest_lantern"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_dragonboat" => StateBehavior { poses: &["fest_dragonboat"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_midautumn" => StateBehavior { poses: &["fest_midautumn"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        "fest_national" => StateBehavior { poses: &["fest_national"], tail_amp: 0.24, tail_freq: 1.0, float: 0.4, ..Default::default() },
        _ => StateBehavior { poses: &["idle", "idle-2", "idle-3"], swap_secs: 34.0, float: 0.45, ..Default::default() },
    }
}

#[derive(Debug, Clone)]
struct ActiveGesture {
    name: &'static str,
    elapsed: f32,
    duration: f32,
}

fn gesture_duration(name: &'static str) -> f32 {
    match name {
        "hop" => 0.62,
        "bounce" => 1.18,
        "spin" => 1.10,
        "shiver" => 0.72,
        "nod" => 0.76,
        "shake" => 0.80,
        "earFlick" | "earFlickL" => 0.34,
        "tailSwish" => 1.10,
        "lookAround" => 2.60,
        "gasp" => 0.54,
        "recoil" => 0.52,
        "squish" => 0.46,
        "pop" => 0.30,
        "drift" => 5.20,
        "flop" => 0.90,
        "leave" => 1.25,
        "talk" => 0.34,
        _ => 0.40,
    }
}

#[inline]
fn ease_in_out(p: f32) -> f32 {
    if p < 0.5 {
        2.0 * p * p
    } else {
        1.0 - (-2.0 * p + 2.0).powi(2) * 0.5
    }
}

#[inline]
fn hump(p: f32) -> f32 {
    (PI * p).sin()
}

fn apply_gesture(g: &ActiveGesture, t: f32, a: &mut PoseParams) {
    let p = (g.elapsed / g.duration).clamp(0.0, 1.0);
    match g.name {
        "hop" => {
            a.bob -= 62.0 * hump(p);
            a.squash += if p < 0.16 {
                -0.09 * hump(p / 0.16)
            } else if p > 0.84 {
                -0.07 * hump((1.0 - p) / 0.16)
            } else {
                0.035
            };
            a.hair_lift += 0.6 * hump(p);
        }
        "bounce" => {
            let q = (p * 2.0) % 1.0;
            let big = if p < 0.5 { 1.0 } else { 0.62 };
            a.bob -= 64.0 * big * hump(q);
            a.squash += if q < 0.14 {
                -0.08 * hump(q / 0.14)
            } else if q > 0.86 {
                -0.06 * hump((1.0 - q) / 0.14)
            } else {
                0.03
            };
            a.hair_lift += 0.55 * hump(q);
        }
        "spin" => {
            a.rot += ease_in_out(p) * TAU;
            a.bob -= 92.0 * hump(p);
            a.hair_lift += 1.1 * hump(p);
            a.squash += 0.04 * hump(p);
        }
        "shiver" => a.shift_x += (t * 74.0).sin() * 3.6 * (1.0 - p),
        "nod" => a.nod += 9.0 * (p * PI * 4.0).sin() * (1.0 - p * 0.4),
        "shake" => {
            let v = (p * PI * 6.0).sin() * (1.0 - p);
            a.head += 0.1 * v;
            a.look_x += 0.8 * v;
        }
        "earFlick" => a.ear_r += 0.3 * hump(p),
        "earFlickL" => a.ear_l -= 0.3 * hump(p),
        "tailSwish" => {
            let e = hump(p);
            a.tail_amp += 0.5 * e;
            a.tail_freq += 1.0 * e;
        }
        "lookAround" => {
            let e = (p.min(1.0 - p) * 5.0).min(1.0);
            let s = (p * PI * 3.0).sin();
            a.look_x += s * 0.95 * e;
            a.look_y -= 0.2 * e;
            a.head += s * 0.04 * e;
        }
        "gasp" => {
            let e = hump(p);
            a.squash += 0.07 * e;
            a.shift_y -= 22.0 * e;
            a.ahoge -= 0.22 * e;
            a.tail_spring -= 0.3 * e;
        }
        "recoil" => {
            let e = hump(p);
            a.shift_x -= 18.0 * e;
            a.lean -= 0.06 * e;
            a.head -= 0.08 * e;
        }
        "squish" => a.squash -= 0.09 * hump(p),
        "pop" => a.squash += 0.035 * (p * PI * 2.0).sin() * (1.0 - p),
        "drift" => {
            let e = hump(p);
            a.shift_y -= 38.0 * e;
            a.hair_lift += 0.85 * e;
            a.kick += 2.6 * e;
            a.rot += (p * TAU).sin() * 0.07;
            a.tail_base -= 0.1 * e;
        }
        "flop" => {
            let e = hump(p);
            a.squash -= 0.07 * e;
            a.ahoge += 0.45 * e;
            a.head += 0.08 * e;
        }
        "leave" => {
            let e = hump(p);
            let wave = (p * PI * 4.0).sin();
            a.rot += wave * 0.05 * (1.0 - p * 0.3);
            a.ear_r += 0.22 * wave * e;
            a.tail_amp += 0.38 * e;
            a.bob -= 14.0 * e;
        }
        "talk" => {
            a.nod += 2.2 * hump(p);
            a.squash += 0.008 * hump(p);
        }
        _ => {}
    }
}

pub struct MeshRigController {
    time: f32,
    params: PoseParams,
    base_state: String,
    override_state: Option<String>,
    override_remaining: f32,
    last_state: String,
    pose_index: usize,
    pose_clock: f32,
    paused_pose: Option<(String, usize, f32)>,
    current_key: Option<String>,
    previous_key: Option<String>,
    wanted_pose: String,
    fade: f32,
    tail_phase: f32,
    blink: f32,
    blink_stage: u8,
    blink_clock: f32,
    next_blink: f32,
    double_blink: bool,
    next_fidget: f32,
    fidget_seq: usize,
    talk_clock: f32,
    gestures: Vec<ActiveGesture>,
    spring_hair_l: SecondOrderSpring,
    spring_hair_r: SecondOrderSpring,
    spring_ahoge: SecondOrderSpring,
    spring_tail: SecondOrderSpring,
    spring_skirt: SecondOrderSpring,
    look_x: SecondOrderSpring,
    look_y: SecondOrderSpring,
    last_draw_calls: Vec<MeshDrawCall>,
    last_win_scale: f32,
    last_pivot_win: [f32; 2],
    last_rot: f32,
}

impl Default for MeshRigController {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshRigController {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            params: PoseParams::default(),
            base_state: "idle".into(),
            override_state: None,
            override_remaining: 0.0,
            last_state: "idle".into(),
            pose_index: 0,
            pose_clock: 0.0,
            paused_pose: None,
            current_key: None,
            previous_key: None,
            wanted_pose: String::new(),
            fade: 1.0,
            tail_phase: 0.0,
            blink: 0.0,
            blink_stage: 0,
            blink_clock: 0.0,
            next_blink: 2.8,
            double_blink: false,
            next_fidget: 16.0,
            fidget_seq: 0,
            talk_clock: 0.0,
            gestures: Vec::new(),
            spring_hair_l: SecondOrderSpring::new(1.25, 0.45, 0.85, 0.0),
            spring_hair_r: SecondOrderSpring::new(1.15, 0.42, 0.85, 0.0),
            spring_ahoge: SecondOrderSpring::new(1.75, 0.36, 1.0, 0.0),
            spring_tail: SecondOrderSpring::new(0.88, 0.68, 0.9, 0.0),
            spring_skirt: SecondOrderSpring::new(1.42, 0.39, 0.85, 0.0),
            look_x: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            look_y: SecondOrderSpring::new(3.0, 0.75, 0.5, 0.0),
            last_draw_calls: Vec::new(),
            last_win_scale: 0.328,
            last_pivot_win: [PET_ANCHOR_X, PET_SEAT_Y - 78.0],
            last_rot: 0.0,
        }
    }

    pub fn play_gesture(&mut self, name: &'static str) {
        self.gestures.retain(|g| g.name != name);
        self.gestures.push(ActiveGesture {
            name,
            elapsed: 0.0,
            duration: gesture_duration(name),
        });
        if name != "talk" && name != "pop" {
            self.spring_tail.impulse(0.35 * if self.fidget_seq % 2 == 0 { 1.0 } else { -1.0 });
            self.spring_ahoge.impulse(1.1);
        }
    }

    pub fn override_state(&mut self, state: &str, duration_secs: f32, gesture: Option<&'static str>) {
        self.override_state = Some(state.to_string());
        self.override_remaining = duration_secs.max(0.2);
        if let Some(g) = gesture {
            self.play_gesture(g);
        }
    }

    pub fn has_active_impulse(&self) -> bool {
        !self.gestures.is_empty()
            || self.fade < 0.999
            || self.blink_stage != 0
            || self.override_state.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        posture: PetPosture,
        activity: PetActivity,
        cursor_rel: [f32; 2],
        drag_vx: f32,
        input: &MeshBehaviorInput,
        mesh_assets: &mut MeshRigAssets,
        pet_scale: f32,
    ) {
        let dt = dt.clamp(0.001, 1.0);
        self.time += dt;

        if self.override_state.is_some() {
            self.override_remaining -= dt;
            if self.override_remaining <= 0.0 {
                self.override_state = None;
                self.override_remaining = 0.0;
            }
        }

        // Choose base behavioral state from live telemetry + posture
        self.base_state = if input.farewell_progress.is_some() {
            "bye".into()
        } else if posture == PetPosture::Dragged {
            "dragged".into()
        } else if activity == PetActivity::Sleeping {
            "sleeping".into()
        } else if posture == PetPosture::SidePeekLeft {
            if input.side_peek_cursor_near {
                "side_peek_left_found"
            } else {
                "side_peek_left"
            }
            .into()
        } else if posture == PetPosture::SidePeekRight {
            if input.side_peek_cursor_near {
                "side_peek_right_found"
            } else {
                "side_peek_right"
            }
            .into()
        } else if input.quota_mood == "empty" {
            "exhausted".into()
        } else if input.is_sulking {
            "sulk".into()
        } else if input.active_sessions >= 3 && activity == PetActivity::Working {
            "swamped".into()
        } else if input.active_sessions == 2 && activity == PetActivity::Working {
            "busy".into()
        } else if activity == PetActivity::Working {
            match input.tool_category.as_str() {
                "reading" => "reading",
                "writing" => "writing",
                "running" => "running",
                "searching" => "searching",
                "drawing" => "drawing",
                "delegating" => "delegating",
                "compacting" => "compacting",
                "asking" => "asking",
                _ if input.subagent_count > 0 => "delegating",
                _ => "thinking",
            }
            .into()
        } else if input.reset_soon {
            "resetSoon".into()
        } else if input.quota_mood == "critical" {
            "tired".into()
        } else if activity == PetActivity::Happy {
            "happy".into()
        } else if activity == PetActivity::ErrorShock {
            "oops".into()
        } else {
            "idle".into()
        };

        let allow_override = match self.base_state.as_str() {
            "bye"
            | "sleeping"
            | "side_peek_left"
            | "side_peek_left_found"
            | "side_peek_right"
            | "side_peek_right_found" => false,
            "dragged" => self.override_state.as_deref() == Some("dizzy"),
            _ => true,
        };
        let active_name = if allow_override {
            self.override_state
                .as_deref()
                .unwrap_or(self.base_state.as_str())
                .to_string()
        } else {
            self.base_state.clone()
        };
        let sb = state_behavior(&active_name);

        if self.last_state != active_name {
            if self.last_state == self.base_state {
                self.paused_pose = Some((self.base_state.clone(), self.pose_index, self.pose_clock));
            }
            if active_name == self.base_state {
                if let Some((ref pn, idx, clk)) = self.paused_pose {
                    if pn == &self.base_state {
                        self.pose_index = idx;
                        self.pose_clock = clk;
                    } else {
                        self.pose_index = 0;
                        self.pose_clock = 0.0;
                    }
                } else {
                    self.pose_index = 0;
                    self.pose_clock = 0.0;
                }
                self.paused_pose = None;
            } else {
                self.pose_index = 0;
                self.pose_clock = 0.0;
            }
            self.last_state = active_name.clone();
        }

        if sb.poses.len() > 1 {
            self.pose_clock += dt;
            if self.pose_clock >= sb.swap_secs {
                self.pose_clock = 0.0;
                self.pose_index = (self.pose_index + 1) % sb.poses.len();
            }
        }
        let pose_name = sb.poses[self.pose_index % sb.poses.len()];
        let winter_pose_key = if input.outfit_winter {
            format!("winter:{pose_name}")
        } else {
            pose_name.to_string()
        };
        if self.wanted_pose != winter_pose_key {
            self.wanted_pose = winter_pose_key;
            if let Ok(Some(resolved_key)) = mesh_assets.ensure_pose(pose_name, input.outfit_winter) {
                if self.current_key.as_deref() != Some(resolved_key.as_str()) {
                    let had_prev = self.current_key.is_some();
                    self.previous_key = self.current_key.replace(resolved_key);
                    self.fade = if had_prev { 0.0 } else { 1.0 };
                    if had_prev {
                        self.play_gesture("pop");
                    }
                    mesh_assets.evict_unused(
                        self.current_key.as_deref(),
                        self.previous_key.as_deref(),
                    );
                }
            }
        }

        if self.fade < 1.0 {
            self.fade = (self.fade + dt / POSE_FADE_SECS).min(1.0);
        }

        // Compute sustained pose targets
        let mut target = PoseParams {
            rot: sb.rot,
            head: sb.head,
            ear_l: sb.ear_l,
            ear_r: sb.ear_r,
            ahoge: sb.ahoge,
            look_y: sb.look_y,
            tail_base: sb.tail_base,
            tail_amp: sb.tail_amp,
            tail_freq: sb.tail_freq,
            shift_y: -sb.float * 8.0,
            hair_lift: sb.hair_lift.unwrap_or(0.08 + sb.float * 0.4),
            hair_wave: sb.hair_wave.unwrap_or(1.5 + sb.float * 1.2),
            kick: sb.kick.unwrap_or(sb.float * 1.2),
            bob: (self.time * 1.5).sin() * (1.5 + sb.float * 8.0),
            breath: sb.breath * ((self.time * 2.0).sin() * 0.5 + 0.5) * 2.2,
            ..Default::default()
        };
        if sb.bounce > 0.0 {
            target.bob -= (self.time * sb.bounce_rate * PI).sin().abs() * sb.bounce;
        }
        if sb.squeeze != 0.0 {
            target.squash = sb.squeeze * ((self.time * 3.4).sin() * 0.5 + 0.5);
        }
        if sb.sway != 0.0 {
            target.head += (self.time * 1.3).sin() * sb.sway;
        }
        if sb.nod_rate > 0.0 {
            target.nod = (self.time * sb.nod_rate * TAU).sin() * sb.nod_size;
        }
        if sb.look_sweep > 0.0 {
            target.look_x = (self.time * 2.0).sin() * sb.look_sweep;
        }
        if sb.wobble > 0.0 {
            target.rot += (self.time * 5.5).sin() * sb.wobble;
            target.head += (self.time * 7.0).sin() * sb.wobble * 0.6;
        }
        if sb.shake > 0.0 {
            target.shift_x = (self.time * 64.0).sin() * sb.shake;
        }

        // Low-quota droop/sag across non-exhausted poses
        let sag = match input.quota_mood.as_str() {
            "critical" => 1.0,
            "low" => 0.5,
            _ => 0.0,
        };
        if sag > 0.0 && active_name != "exhausted" {
            let weight = sag * if active_name == "idle" { 1.0 } else { 0.5 };
            target.ahoge += 0.28 * weight;
            target.ear_l += 0.1 * weight;
            target.ear_r -= 0.1 * weight;
            target.hair_lift *= 1.0 - 0.8 * weight;
            target.tail_amp *= 1.0 - 0.55 * weight;
            target.tail_freq *= 1.0 - 0.3 * weight;
            target.shift_y *= 1.0 - 0.8 * weight;
        }

        // Subtle cursor gaze tracking
        let cur_lx = (cursor_rel[0] / 360.0).clamp(-1.0, 1.0);
        let cur_ly = (cursor_rel[1] / 360.0).clamp(-1.0, 1.0);
        let g_lx = self.look_x.update(dt, cur_lx);
        let g_ly = self.look_y.update(dt, cur_ly);
        if sb.look_sweep == 0.0 && !sb.no_fidget {
            target.look_x += g_lx * 0.55;
            target.look_y += g_ly * 0.45;
            target.head += g_lx * 0.03;
        }

        // Smooth parameter interpolation
        let rate = 1.0 - (-dt * if active_name == "dragged" { 16.0 } else { 6.0 }).exp();
        let lerp = |a: f32, b: f32| a + (b - a) * rate;
        self.params.rot = lerp(self.params.rot, target.rot);
        self.params.squash = lerp(self.params.squash, target.squash);
        self.params.bob = lerp(self.params.bob, target.bob);
        self.params.shift_x = lerp(self.params.shift_x, target.shift_x);
        self.params.shift_y = lerp(self.params.shift_y, target.shift_y);
        self.params.lean = lerp(self.params.lean, target.lean);
        self.params.head = lerp(self.params.head, target.head);
        self.params.nod = lerp(self.params.nod, target.nod);
        self.params.look_x = lerp(self.params.look_x, target.look_x);
        self.params.look_y = lerp(self.params.look_y, target.look_y);
        self.params.ear_l = lerp(self.params.ear_l, target.ear_l);
        self.params.ear_r = lerp(self.params.ear_r, target.ear_r);
        self.params.ahoge = lerp(self.params.ahoge, target.ahoge);
        self.params.hair_wave = lerp(self.params.hair_wave, target.hair_wave);
        self.params.hair_lift = lerp(self.params.hair_lift, target.hair_lift);
        self.params.tail_base = lerp(self.params.tail_base, target.tail_base);
        self.params.tail_amp = lerp(self.params.tail_amp, target.tail_amp);
        self.params.tail_freq = lerp(self.params.tail_freq, target.tail_freq);
        self.params.kick = lerp(self.params.kick, target.kick);
        self.params.breath = lerp(self.params.breath, target.breath);

        // Advance active gestures
        let mut add = PoseParams {
            rot: 0.0,
            squash: 0.0,
            bob: 0.0,
            shift_x: 0.0,
            shift_y: 0.0,
            lean: 0.0,
            head: 0.0,
            nod: 0.0,
            look_x: 0.0,
            look_y: 0.0,
            ear_l: 0.0,
            ear_r: 0.0,
            ahoge: 0.0,
            hair_sway_l: 0.0,
            hair_sway_r: 0.0,
            hair_wave: 0.0,
            hair_lift: 0.0,
            tail_base: 0.0,
            tail_amp: 0.0,
            tail_freq: 0.0,
            tail_spring: 0.0,
            tail_phase: 0.0,
            kick: 0.0,
            skirt: 0.0,
            breath: 0.0,
            opacity: 0.0,
        };
        for g in &mut self.gestures {
            g.elapsed += dt;
            apply_gesture(g, self.time, &mut add);
        }
        self.gestures.retain(|g| g.elapsed < g.duration);

        let vx = drag_vx.clamp(-2600.0, 2600.0);
        let hair_l = self.spring_hair_l.update(dt, -vx * 0.017);
        let hair_r = self.spring_hair_r.update(dt, -vx * 0.020);
        let ahoge_sp = self.spring_ahoge.update(dt, -vx * 0.00032);
        let tail_sp = self.spring_tail.update(dt, vx * 0.00048);
        let skirt_sp = self.spring_skirt.update(dt, -vx * 0.006);

        let mut out = self.params;
        out.rot += add.rot + (vx * 0.00004).clamp(-0.34, 0.34);
        out.squash += add.squash;
        out.bob += add.bob;
        out.shift_x += add.shift_x;
        out.shift_y += add.shift_y;
        out.lean = (out.lean + add.lean + vx * 0.00002).clamp(-0.28, 0.28);
        out.head += add.head;
        out.nod += add.nod;
        out.look_x += add.look_x;
        out.look_y += add.look_y;
        out.ear_l += add.ear_l;
        out.ear_r += add.ear_r;
        out.ahoge += add.ahoge + ahoge_sp + (self.time * 2.3).sin() * 0.016;
        out.hair_sway_l = hair_l;
        out.hair_sway_r = hair_r;
        out.hair_wave += add.hair_wave;
        out.hair_lift += add.hair_lift;
        out.tail_base += add.tail_base;
        out.tail_amp += add.tail_amp;
        out.tail_freq = (out.tail_freq + add.tail_freq).max(0.0);
        out.tail_spring += add.tail_spring + tail_sp;
        self.tail_phase = (self.tail_phase + dt * out.tail_freq * TAU) % TAU;
        out.tail_phase = self.tail_phase;
        out.kick += add.kick;
        out.skirt = skirt_sp + (self.time * 1.15).sin() * 0.9;
        out.opacity = (1.0 + add.opacity).clamp(0.0, 1.0);

        // Talk nod while speech bubble is active
        if input.is_talking && !sb.no_fidget {
            self.talk_clock -= dt;
            if self.talk_clock <= 0.0 {
                self.play_gesture("talk");
                self.talk_clock = 0.42;
            }
        }

        // Natural single/double blink state machine
        self.next_blink -= dt;
        if self.blink_stage == 0 && self.next_blink <= 0.0 && !sb.no_blink {
            self.blink_stage = 1;
            self.blink_clock = 0.0;
            self.double_blink = self.fidget_seq % 6 == 0;
            self.fidget_seq = self.fidget_seq.wrapping_add(1);
            self.next_blink = 2.8 + (self.time * 1.9).sin().abs() * 3.0;
        }
        match self.blink_stage {
            1 => {
                self.blink_clock += dt;
                self.blink = (self.blink_clock / 0.06).clamp(0.0, 1.0);
                if self.blink_clock >= 0.10 {
                    self.blink_stage = 2;
                    self.blink_clock = 0.0;
                }
            }
            2 => {
                self.blink_clock += dt;
                self.blink = 1.0 - (self.blink_clock / 0.10).clamp(0.0, 1.0);
                if self.blink_clock >= 0.10 {
                    if self.double_blink {
                        self.double_blink = false;
                        self.blink_stage = 1;
                        self.blink_clock = 0.0;
                    } else {
                        self.blink_stage = 0;
                    }
                }
            }
            _ => self.blink = 0.0,
        }

        // Subtle idle vignettes & ear flicks
        self.next_fidget -= dt;
        if self.next_fidget <= 0.0 && !sb.no_fidget && active_name != "exhausted" {
            self.fidget_seq = self.fidget_seq.wrapping_add(1);
            if active_name != "idle" {
                let g = match self.fidget_seq % 3 {
                    0 => "earFlick",
                    1 => "earFlickL",
                    _ => "tailSwish",
                };
                self.play_gesture(g);
                self.next_fidget = 19.0;
            } else if input.is_late_night {
                let st = if input.outfit_winter && self.fidget_seq % 3 == 0 {
                    "greet_night"
                } else if self.fidget_seq % 2 == 0 {
                    "yawn"
                } else {
                    "stretch"
                };
                self.override_state(st, 3.6, Some("flop"));
                self.next_fidget = 26.0;
            } else if self.fidget_seq % 3 == 0 {
                let st = match self.fidget_seq % 5 {
                    0 => "hum",
                    1 => "stretch",
                    2 => "float",
                    3 => if input.outfit_winter { "fest_spring" } else { "forgiven" },
                    _ => "greet_afternoon",
                };
                self.override_state(st, 5.2, Some("pop"));
                self.next_fidget = 28.0;
            } else {
                let g = match self.fidget_seq % 4 {
                    0 => "lookAround",
                    1 => "earFlick",
                    2 => "tailSwish",
                    _ => "hop",
                };
                self.play_gesture(g);
                self.next_fidget = 16.0;
            }
        }

        // Build deformed GPU draw calls for previous (crossfading) & current pose
        let stage_cx = mesh_assets.config.stage_w * 0.5;
        let stage_h = mesh_assets.config.stage_h;
        let win_scale = (mesh_assets.config.target_height / stage_h.max(1.0)) * pet_scale;
        let pivot_win = [
            PET_ANCHOR_X + out.shift_x * win_scale,
            PET_SEAT_Y - (stage_h - STAGE_PIVOT_Y) * win_scale + (out.bob + out.shift_y) * win_scale,
        ];
        self.last_win_scale = win_scale;
        self.last_pivot_win = pivot_win;
        self.last_rot = out.rot;

        let mut calls = Vec::with_capacity(6);
        if self.fade < 1.0 {
            if let Some(prev_k) = self.previous_key.as_deref() {
                if let Some(prev) = mesh_assets.get_pose(prev_k) {
                    let prev_alpha = out.opacity * ((1.0 - self.fade) * 2.2).clamp(0.0, 1.0);
                    append_pose_calls(
                        &mut calls,
                        prev,
                        &out,
                        self.time,
                        0.0,
                        prev_alpha,
                        stage_cx,
                        win_scale,
                        pivot_win,
                    );
                }
            }
        }
        if let Some(curr_k) = self.current_key.as_deref() {
            if let Some(curr) = mesh_assets.get_pose(curr_k) {
                let curr_alpha = out.opacity * (self.fade * 1.8).clamp(0.0, 1.0);
                let blink_a = if self.fade >= 1.0 { out.opacity * self.blink } else { 0.0 };
                append_pose_calls(
                    &mut calls,
                    curr,
                    &out,
                    self.time,
                    blink_a,
                    curr_alpha,
                    stage_cx,
                    win_scale,
                    pivot_win,
                );
            }
        }

        // Floating miniature subagent clones (up to 4) only while actively working
        let clones = input.subagent_count.min(4);
        if clones > 0 && activity == PetActivity::Working && input.quota_mood != "empty" {
            if let Some(clone_key) = mesh_assets.ensure_clone_texture(input.outfit_winter) {
                for idx in 0..clones {
                    let side = if idx % 2 == 0 { -1.0f32 } else { 1.0f32 };
                    let tier = (idx / 2) as f32;
                    let ph = self.time * 2.1 + idx as f32 * 1.7;
                    let cx = PET_ANCHOR_X + side * (86.0 + tier * 34.0) + ph.cos() * 6.0;
                    let cy = PET_SEAT_Y - (108.0 + tier * 36.0) + (ph * 1.3).sin() * 8.0;
                    let cw = 48.0 * pet_scale;
                    let ch = 55.0 * pet_scale;
                    let hw = cw * 0.5;
                    let hh = ch * 0.5;
                    let col = [1.0, 1.0, 1.0, 0.92 * out.opacity];
                    calls.push(MeshDrawCall {
                        texture_key: clone_key.clone(),
                        vertices: vec![
                            MeshVertex { pos: [cx - hw, cy - hh], uv: [0.0, 0.0], color: col },
                            MeshVertex { pos: [cx + hw, cy - hh], uv: [1.0, 0.0], color: col },
                            MeshVertex { pos: [cx + hw, cy + hh], uv: [1.0, 1.0], color: col },
                            MeshVertex { pos: [cx - hw, cy + hh], uv: [0.0, 1.0], color: col },
                        ],
                        indices: vec![0, 1, 2, 0, 2, 3],
                    });
                }
            }
        }

        if let Some(p) = input.farewell_progress {
            if p > 0.70 {
                let fade = ((1.0 - p) / 0.30).clamp(0.0, 1.0);
                for mc in &mut calls {
                    for v in &mut mc.vertices {
                        v.color[3] *= fade;
                    }
                }
            }
        }
        self.last_draw_calls = calls;
    }

    pub fn draw_calls(&self) -> &[MeshDrawCall] {
        &self.last_draw_calls
    }

    pub fn hit_test(&self, mesh_assets: &MeshRigAssets, px: f32, py: f32) -> PetHitZone {
        let Some(key) = self.current_key.as_deref() else {
            return PetHitZone::None;
        };
        let Some(pose) = mesh_assets.get_pose(key) else {
            return PetHitZone::None;
        };
        let stage_cx = mesh_assets.config.stage_w * 0.5;
        let dx = px - self.last_pivot_win[0];
        let dy = py - self.last_pivot_win[1];
        let c = self.last_rot.cos();
        let s = self.last_rot.sin();
        let inv_scale = 1.0 / self.last_win_scale.max(0.01);
        let stage_x = (dx * c + dy * s) * inv_scale + stage_cx;
        let stage_y = (-dx * s + dy * c) * inv_scale + STAGE_PIVOT_Y;
        let local_x = stage_x - pose.offset_x;
        let local_y = stage_y;

        if let Some(tail) = &pose.tail {
            let tx = local_x - tail.rect[0] as f32;
            let ty = local_y - tail.rect[1] as f32;
            if tail.alpha.alpha_at(tx, ty) > 40 {
                return PetHitZone::Tail;
            }
        }

        for [ox, oy] in [[0.0, 0.0], [-5.0, 0.0], [5.0, 0.0], [0.0, -5.0], [0.0, 5.0]] {
            if pose.alpha.alpha_at(local_x + ox, local_y + oy) > 40 {
                if local_y < pose.landmarks.neck[1] + 24.0 {
                    return PetHitZone::Head;
                }
                return PetHitZone::Body;
            }
        }
        PetHitZone::None
    }
}

#[inline]
fn rotate_around(q: &mut [f32; 2], px: f32, py: f32, angle: f32) {
    if angle.abs() < 1e-6 {
        return;
    }
    let c = angle.cos();
    let s = angle.sin();
    let dx = q[0] - px;
    let dy = q[1] - py;
    q[0] = px + dx * c - dy * s;
    q[1] = py + dx * s + dy * c;
}

#[allow(clippy::too_many_arguments)]
fn append_pose_calls(
    out: &mut Vec<MeshDrawCall>,
    pose: &BuiltMeshPose,
    p: &PoseParams,
    t: f32,
    blink_opacity: f32,
    body_opacity: f32,
    stage_cx: f32,
    win_scale: f32,
    pivot_win: [f32; 2],
) {
    if body_opacity <= 0.002 {
        return;
    }
    let cos_r = p.rot.cos();
    let sin_r = p.rot.sin();
    let to_win = |sx: f32, sy: f32| -> [f32; 2] {
        let dx = (sx - stage_cx) * win_scale;
        let dy = (sy - STAGE_PIVOT_Y) * win_scale;
        [
            pivot_win[0] + dx * cos_r - dy * sin_r,
            pivot_win[1] + dx * sin_r + dy * cos_r,
        ]
    };

    let l = &pose.landmarks;
    let w = &pose.weights;
    let h = pose.height as f32;
    let lift_far = p.hair_lift * 15.0;
    let spread_far = p.hair_lift * 9.0;
    let body_col = [1.0, 1.0, 1.0, body_opacity];

    let mut body_verts = Vec::with_capacity(pose.rest.len());
    for i in 0..pose.rest.len() {
        let mut q = pose.rest[i];
        let hl = w.hair_l[i];
        if hl > 0.0 {
            q[0] += hl
                * (p.hair_sway_l
                    + p.hair_wave * (q[1] * 0.021 + t * 1.15).sin()
                    + p.hair_wave * 0.5 * (q[1] * 0.047 - t * 0.8).sin()
                    - spread_far);
            q[1] -= hl * (lift_far + p.hair_wave * 0.35 * (q[0] * 0.03 + t * 0.9).sin());
        }
        let hr = w.hair_r[i];
        if hr > 0.0 {
            q[0] += hr
                * (p.hair_sway_r
                    + p.hair_wave * (q[1] * 0.023 + t * 1.05 + 1.6).sin()
                    + p.hair_wave * 0.5 * (q[1] * 0.05 - t * 0.7 + 2.2).sin()
                    + spread_far);
            q[1] -= hr * (lift_far + p.hair_wave * 0.35 * (q[0] * 0.03 + t * 0.85 + 1.0).sin());
        }
        if let (Some(piv), wt) = (l.ear_pivot_l, w.ear_l[i]) {
            if wt > 0.0 {
                rotate_around(&mut q, piv[0], piv[1], p.ear_l * wt);
            }
        }
        if let (Some(piv), wt) = (l.ear_pivot_r, w.ear_r[i]) {
            if wt > 0.0 {
                rotate_around(&mut q, piv[0], piv[1], p.ear_r * wt);
            }
        }
        if let (Some(piv), wt) = (l.ahoge_root, w.ahoge[i]) {
            if wt > 0.0 {
                rotate_around(&mut q, piv[0], piv[1], p.ahoge * wt);
            }
        }
        if w.skirt[i] > 0.0 {
            q[0] += w.skirt[i] * p.skirt;
            q[1] -= w.skirt[i] * p.hair_lift * 3.0;
        }
        if w.leg_l[i] > 0.0 {
            q[0] += w.leg_l[i] * p.kick * (t * 5.5).sin();
        }
        if w.leg_r[i] > 0.0 {
            q[0] += w.leg_r[i] * p.kick * (t * 5.5 + PI).sin();
        }
        if w.chest[i] > 0.0 {
            q[1] -= w.chest[i] * p.breath;
        }
        if w.face[i] > 0.0 {
            q[0] += w.face[i] * p.look_x * 6.0;
            q[1] += w.face[i] * p.look_y * 4.0;
        }
        if w.back[i] > 0.0 {
            q[0] -= w.back[i] * p.look_x * 3.0;
            q[1] -= w.back[i] * p.look_y * 1.8;
        }
        if w.head[i] > 0.0 {
            rotate_around(&mut q, l.neck[0], l.neck[1], p.head * w.head[i]);
            q[1] += w.head[i] * p.nod;
        }
        if w.spine[i] > 0.0 {
            rotate_around(&mut q, l.mx, 490.0, p.lean * w.spine[i]);
        }
        q[0] = l.mx + (q[0] - l.mx) * (1.0 - p.squash * 0.55);
        q[1] = h + (q[1] - h) * (1.0 + p.squash);
        let pos = to_win(q[0] + pose.offset_x, q[1]);
        body_verts.push(MeshVertex {
            pos,
            uv: pose.uvs[i],
            color: body_col,
        });
    }

    if let Some(blink) = &pose.blink {
        if blink_opacity > 0.002 && !blink.indices.is_empty() {
            let blink_col = [1.0, 1.0, 1.0, blink_opacity];
            let bverts: Vec<MeshVertex> = body_verts
                .iter()
                .zip(blink.uvs.iter())
                .map(|(v, &uv)| MeshVertex {
                    pos: v.pos,
                    uv,
                    color: blink_col,
                })
                .collect();
            out.push(MeshDrawCall {
                texture_key: pose.body_tex_key.clone(),
                vertices: body_verts,
                indices: pose.indices.clone(),
            });
            out.push(MeshDrawCall {
                texture_key: blink.tex_key.clone(),
                vertices: bverts,
                indices: blink.indices.clone(),
            });
        } else {
            out.push(MeshDrawCall {
                texture_key: pose.body_tex_key.clone(),
                vertices: body_verts,
                indices: pose.indices.clone(),
            });
        }
    } else {
        out.push(MeshDrawCall {
            texture_key: pose.body_tex_key.clone(),
            vertices: body_verts,
            indices: pose.indices.clone(),
        });
    }

    if let Some(tail) = &pose.tail {
        let follow_x = smoothstep(430.0, 515.0, tail.root[1])
            * smoothstep(575.0, 530.0, tail.root[1])
            * p.skirt;
        let mut tverts = Vec::with_capacity(tail.rest.len());
        for i in 0..tail.rest.len() {
            let mut q = tail.rest[i];
            let u = tail.along[i];
            let wave = p.tail_amp * (p.tail_phase - u * 3.2).sin();
            let ang = (wave * 0.72 + p.tail_base + p.tail_spring) * u * (0.35 + u * 0.65);
            rotate_around(&mut q, tail.root[0], tail.root[1], ang);
            q[0] += follow_x;
            q[0] = l.mx + (q[0] - l.mx) * (1.0 - p.squash * 0.55);
            q[1] = h + (q[1] - h) * (1.0 + p.squash);
            tverts.push(MeshVertex {
                pos: to_win(q[0] + pose.offset_x, q[1]),
                uv: tail.uvs[i],
                color: body_col,
            });
        }
        out.push(MeshDrawCall {
            texture_key: tail.tex_key.clone(),
            vertices: tverts,
            indices: tail.indices.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig_schema::RigConfig;

    #[test]
    fn mesh_rig_loads_resolves_deforms_and_hit_tests() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_mesh_rig_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let art_dir = dir.join("art");
        let winter_dir = art_dir.join("winter");
        std::fs::create_dir_all(&winter_dir).unwrap();

        let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([140, 130, 255, 255]));
        let mut webp_bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut webp_bytes),
            image::ImageFormat::WebP,
        )
        .expect("encode synthetic WebP");

        for pose in [
            "idle",
            "writing",
            "asking",
            "fest_halloween",
            "edge_left",
            "edge_left_peek",
            "edge_right",
            "edge_right_peek",
            "bye",
        ] {
            std::fs::write(art_dir.join(format!("{pose}.webp")), &webp_bytes).unwrap();
        }
        std::fs::write(winter_dir.join("idle.webp"), &webp_bytes).unwrap();
        std::fs::write(winter_dir.join("asking.webp"), &webp_bytes).unwrap();

        let default_rig_json = r#"{
            "idle": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "writing": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "asking": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "listening": { "alias": "asking" },
            "fest_halloween": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "edge_left": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "edge_left_peek": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "edge_right": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "edge_right_peek": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "bye": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] }
        }"#;
        let winter_rig_json = r#"{
            "idle": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "asking": { "size": [32, 32], "eyes": [[10, 12], [22, 12]] },
            "listening": { "alias": "asking" },
            "fest_halloween": { "alias": "idle" }
        }"#;
        std::fs::write(art_dir.join("rig.json"), default_rig_json).unwrap();
        std::fs::write(winter_dir.join("rig.json"), winter_rig_json).unwrap();
        std::fs::write(
            dir.join("rig.toml"),
            r#"version = 3
canvas_width = 512.0
canvas_height = 512.0
hit_scale_ref = 1.0

[mesh_rig]
rig_json = "art/rig.json"
art_prefix = "art/"
winter_rig_json = "art/winter/rig.json"
winter_art_prefix = "art/winter/"
stage_w = 64.0
stage_h = 64.0
target_height = 180.0
"#,
        )
        .unwrap();

        let source = PackSource::open(&dir).expect("open synthetic mesh pack dir");
        let rig_raw = source.read_to_string("rig.toml").expect("read rig.toml");
        let rig: RigConfig = toml::from_str(&rig_raw).expect("parse rig.toml");
        let mesh_cfg = rig.mesh_rig.expect("mesh_rig config");

        let mut assets = MeshRigAssets::load(&source, mesh_cfg).expect("load MeshRigAssets");
        assert_eq!(assets.default_poses.len(), 10);
        assert_eq!(assets.winter_poses.len(), 4);

        // Alias resolution in winter mode & festival costume preservation
        let (winter_key, _, _, _) = assets
            .resolve_pose("listening", true)
            .expect("winter alias listening -> asking");
        assert!(winter_key.starts_with("winter:"), "got {winter_key}");
        let (fest_key, fest_prefix, _, _) = assets
            .resolve_pose("fest_halloween", true)
            .expect("fest_halloween must preserve festival costume");
        assert_eq!(fest_key, "fest_halloween");
        assert!(!fest_prefix.contains("winter"), "got {fest_prefix}");

        let mut ctrl = MeshRigController::new();
        let input = MeshBehaviorInput::default();
        for _ in 0..4 {
            ctrl.update(
                0.016,
                PetPosture::Grounded,
                PetActivity::Idle,
                [0.0, 0.0],
                0.0,
                &input,
                &mut assets,
                1.0,
            );
        }
        let calls = ctrl.draw_calls();
        assert!(!calls.is_empty(), "expected non-empty mesh draw calls");
        for call in calls {
            assert!(!call.vertices.is_empty());
            assert!(!call.indices.is_empty());
            for v in &call.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
                assert!(v.uv[0].is_finite() && v.uv[1].is_finite());
            }
        }

        // Crossfade to writing pose produces valid finite geometry
        ctrl.update(
            0.032,
            PetPosture::Grounded,
            PetActivity::Working,
            [12.0, -8.0],
            0.0,
            &MeshBehaviorInput {
                tool_category: "writing".into(),
                ..Default::default()
            },
            &mut assets,
            1.0,
        );
        assert!(!ctrl.draw_calls().is_empty());
        for call in ctrl.draw_calls() {
            for v in &call.vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
        }

        // Hit-test around sprite center returns a non-None zone
        let hit_y = ctrl.last_pivot_win[1] + (16.0 - STAGE_PIVOT_Y) * ctrl.last_win_scale;
        let zone = ctrl.hit_test(&assets, ctrl.last_pivot_win[0], hit_y);
        assert_ne!(zone, PetHitZone::None, "expected body/head/tail hit near center");

        // Window-side peek postures map to matching flat clinging edges
        for (posture, near, expected_pose) in [
            (PetPosture::SidePeekLeft, false, "edge_right"),
            (PetPosture::SidePeekLeft, true, "edge_right_peek"),
            (PetPosture::SidePeekRight, false, "edge_left"),
            (PetPosture::SidePeekRight, true, "edge_left_peek"),
        ] {
            let peek_input = MeshBehaviorInput {
                side_peek_cursor_near: near,
                ..Default::default()
            };
            ctrl.update(0.05, posture, PetActivity::Idle, [0.0, 0.0], 0.0, &peek_input, &mut assets, 1.0);
            assert_eq!(ctrl.current_key.as_deref(), Some(expected_pose));
        }

        // High-priority postures ignore normal overrides; dragged still allows dizzy; leave animates cleanly
        ctrl.override_state("petted", 3.0, None);
        for (posture, activity, input_ov, expected) in [
            (PetPosture::SidePeekLeft, PetActivity::Idle, MeshBehaviorInput::default(), "side_peek_left"),
            (PetPosture::CornerRest, PetActivity::Sleeping, MeshBehaviorInput::default(), "sleeping"),
            (
                PetPosture::Grounded,
                PetActivity::Idle,
                MeshBehaviorInput {
                    farewell_progress: Some(0.5),
                    ..Default::default()
                },
                "bye",
            ),
            (PetPosture::Dragged, PetActivity::Idle, MeshBehaviorInput::default(), "dragged"),
        ] {
            ctrl.update(0.02, posture, activity, [0.0, 0.0], 0.0, &input_ov, &mut assets, 1.0);
            assert_eq!(ctrl.last_state, expected);
        }
        ctrl.override_state("dizzy", 2.0, None);
        ctrl.update(0.02, PetPosture::Dragged, PetActivity::Idle, [0.0, 0.0], 0.0, &MeshBehaviorInput::default(), &mut assets, 1.0);
        assert_eq!(ctrl.last_state, "dizzy");
        let mut leave_params = PoseParams::default();
        apply_gesture(
            &ActiveGesture {
                name: "leave",
                elapsed: 0.3,
                duration: gesture_duration("leave"),
            },
            0.3,
            &mut leave_params,
        );
        assert!(leave_params.tail_amp > 0.0 && leave_params.rot.is_finite());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
