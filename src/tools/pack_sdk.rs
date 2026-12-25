use crate::dialogue::CorpusFile;
use crate::pack_source::PackSource;
use crate::puppet::{LoadedTexture, PuppetAssets};
use crate::render::overlay_ui::parse_hex_rgba;
use crate::rig_schema::{BonesConfig, PartSpec, RigConfig, load_pack_manifest};
use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage, imageops};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

/// Options for cutting an AI-generated `#00FF00` green-screen grid into pack sprites.
#[derive(Debug, Clone)]
pub struct CutSheetOptions {
    pub input: PathBuf,
    pub out_dir: PathBuf,
    pub grid: String,
    pub names: Vec<String>,
    pub max_dim: Option<u32>,
    pub pad: u32,
    pub align_chin_self: bool,
    pub align_chin_to: Option<PathBuf>,
    pub out_plaque: Option<PathBuf>,
}

/// Remove neon-green chroma-key background with analytical despill and isolated speck cleanup.
pub fn chroma_key_to_rgba(img: &DynamicImage) -> RgbaImage {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let mut out = RgbaImage::new(w, h);

    for (x, y, px) in rgb.enumerate_pixels() {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;

        let max_rb = r.max(b);
        let g_excess = g - max_rb;

        let alpha = if g_excess <= 0.08 || g < 0.22 {
            1.0
        } else if g_excess >= 0.72 {
            0.0
        } else {
            let t = (g_excess - 0.08) / (0.72 - 0.08);
            (1.0 - t).clamp(0.0, 1.0)
        };

        if alpha <= 0.02 {
            out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            continue;
        }

        let (fr, fg, fb) = if alpha < 0.99 && g_excess > 0.08 {
            let inv_a = 1.0 / alpha.max(0.25);
            let ur = (r * inv_a).clamp(0.0, 1.0);
            let ub = (b * inv_a).clamp(0.0, 1.0);
            let ug_raw = ((g - (1.0 - alpha)) * inv_a).clamp(0.0, 1.0);
            let ug = ug_raw.min(ur.max(ub) + 0.02);
            (ur, ug, ub)
        } else if g_excess > 0.02 {
            (r, g.min(max_rb + 0.02), b)
        } else {
            (r, g, b)
        };

        out.put_pixel(
            x,
            y,
            Rgba([
                (fr * 255.0).round().clamp(0.0, 255.0) as u8,
                (fg * 255.0).round().clamp(0.0, 255.0) as u8,
                (fb * 255.0).round().clamp(0.0, 255.0) as u8,
                (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
            ]),
        );
    }

    despeckle_isolated(&mut out);
    out
}

fn despeckle_isolated(img: &mut RgbaImage) {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 {
        return;
    }

    let snapshot = img.clone();
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            if snapshot.get_pixel(x, y)[3] == 0 {
                continue;
            }
            let mut neighbors = 0u32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = (x as i32 + dx) as u32;
                    let ny = (y as i32 + dy) as u32;
                    if snapshot.get_pixel(nx, ny)[3] > 24 {
                        neighbors += 1;
                    }
                }
            }
            if neighbors <= 1 {
                img.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            }
        }
    }

    let mut visited = vec![false; (w * h) as usize];
    let mut queue = VecDeque::new();
    let mut component = Vec::new();

    for sy in 0..h {
        for sx in 0..w {
            let idx = (sy * w + sx) as usize;
            if visited[idx] || img.get_pixel(sx, sy)[3] <= 12 {
                continue;
            }
            visited[idx] = true;
            queue.clear();
            component.clear();
            queue.push_back((sx, sy));
            component.push((sx, sy));

            while let Some((cx, cy)) = queue.pop_front() {
                for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = cx as i32 + dx;
                    let ny = cy as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let (ux, uy) = (nx as u32, ny as u32);
                    let nidx = (uy * w + ux) as usize;
                    if !visited[nidx] && img.get_pixel(ux, uy)[3] > 12 {
                        visited[nidx] = true;
                        queue.push_back((ux, uy));
                        component.push((ux, uy));
                    }
                }
            }

            if component.len() < 20 {
                for &(px, py) in &component {
                    img.put_pixel(px, py, Rgba([0, 0, 0, 0]));
                }
            }
        }
    }
}

pub fn run_blend_blink(
    base_path: &Path,
    edited_path: &Path,
    out_path: &Path,
    x_min: f32,
    x_max: f32,
    y_min: f32,
    y_max: f32,
) -> Result<String, String> {
    let base_img = image::open(base_path)
        .map_err(|e| format!("open base {}: {e}", base_path.display()))?
        .to_rgba8();
    let (bw, bh) = base_img.dimensions();
    if bw == 0 || bh == 0 {
        return Err("base image is empty".into());
    }

    let edited_dyn = image::open(edited_path)
        .map_err(|e| format!("open edited {}: {e}", edited_path.display()))?;
    let edited_raw = edited_dyn.to_rgba8();
    let (ew, eh) = edited_raw.dimensions();
    let border_green = [
        (0, 0),
        (ew.saturating_sub(1), 0),
        (0, eh.saturating_sub(1)),
        (ew.saturating_sub(1), eh.saturating_sub(1)),
    ]
    .iter()
    .any(|&(bx, by)| {
        let p = edited_raw.get_pixel(bx, by);
        p[3] > 200
            && p[1] as i32 > p[0] as i32 + 40
            && p[1] as i32 > p[2] as i32 + 40
    });
    let edited_cropped = if border_green {
        let keyed = chroma_key_to_rgba(&edited_dyn);
        if let Some(bbox) = alpha_bbox(&keyed, 20) {
            crop_with_padding(&keyed, bbox, 0)
        } else {
            return Err("edited image became empty after chroma-key removal".into());
        }
    } else {
        edited_raw
    };
    let edited_fit = imageops::resize(
        &edited_cropped,
        bw,
        bh,
        image::imageops::FilterType::Lanczos3,
    );

    let x0 = (x_min.clamp(0.0, 1.0)) * bw as f32;
    let x1 = (x_max.clamp(0.0, 1.0)) * bw as f32;
    let y0 = (y_min.clamp(0.0, 1.0)) * bh as f32;
    let y1 = (y_max.clamp(0.0, 1.0)) * bh as f32;
    if x1 <= x0 || y1 <= y0 {
        return Err("blend box must have x_max > x_min and y_max > y_min".into());
    }
    let feather = 8.0f32;
    let smooth = |edge0: f32, edge1: f32, x: f32| -> f32 {
        let t = ((x - edge0) / (edge1 - edge0).max(0.001)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    let mut out = base_img.clone();
    let mut blended_px = 0u64;
    for y in 0..bh {
        let py = y as f32 + 0.5;
        let wy = smooth(y0 - feather, y0 + feather * 0.5, py)
            * (1.0 - smooth(y1 - feather * 0.5, y1 + feather, py));
        if wy <= 0.001 {
            continue;
        }
        for x in 0..bw {
            let px = x as f32 + 0.5;
            let wx = smooth(x0 - feather, x0 + feather * 0.5, px)
                * (1.0 - smooth(x1 - feather * 0.5, x1 + feather, px));
            let w = (wx * wy).clamp(0.0, 1.0);
            if w <= 0.001 {
                continue;
            }
            let bp = *base_img.get_pixel(x, y);
            let ep = *edited_fit.get_pixel(x, y);
            let ew_a = (ep[3] as f32 / 255.0) * w;
            let r = (bp[0] as f32 * (1.0 - ew_a) + ep[0] as f32 * ew_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            let g = (bp[1] as f32 * (1.0 - ew_a) + ep[1] as f32 * ew_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            let b = (bp[2] as f32 * (1.0 - ew_a) + ep[2] as f32 * ew_a)
                .round()
                .clamp(0.0, 255.0) as u8;
            out.put_pixel(x, y, Rgba([r, g, b, bp[3]]));
            blended_px += 1;
        }
    }

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    out.save(out_path)
        .map_err(|e| format!("save {}: {e}", out_path.display()))?;
    Ok(format!(
        "Blended blink sprite {} ({bw}x{bh}, {blended_px} pixels in feathered region)",
        out_path.display()
    ))
}

fn alpha_bbox(img: &RgbaImage, alpha_threshold: u8) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = img.dimensions();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] > alpha_threshold {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }

    if found {
        Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
    } else {
        None
    }
}

fn crop_with_padding(img: &RgbaImage, rect: (u32, u32, u32, u32), pad: u32) -> RgbaImage {
    let (rx, ry, rw, rh) = rect;
    let mut out = RgbaImage::new(rw + pad * 2, rh + pad * 2);
    let sub = imageops::crop_imm(img, rx, ry, rw, rh).to_image();
    imageops::overlay(&mut out, &sub, pad as i64, pad as i64);
    out
}

fn crop_and_cap_sprite(
    cell: &RgbaImage,
    pad: u32,
    max_side: Option<u32>,
    label: &str,
) -> Result<RgbaImage, String> {
    let bbox = alpha_bbox(cell, 8).ok_or_else(|| format!("Empty sprite for '{label}'"))?;
    let cropped = crop_with_padding(cell, bbox, pad);
    let (cw, ch) = cropped.dimensions();
    if let Some(limit) = max_side {
        if limit > 0 && cw.max(ch) > limit {
            let s = limit as f32 / cw.max(ch) as f32;
            let nw = ((cw as f32 * s).round() as u32).max(1);
            let nh = ((ch as f32 * s).round() as u32).max(1);
            return Ok(imageops::resize(&cropped, nw, nh, imageops::FilterType::Lanczos3));
        }
    }
    Ok(cropped)
}

fn save_cropped_capped(
    cell: &RgbaImage,
    out_path: &Path,
    pad: u32,
    max_side: Option<u32>,
) -> Result<(u32, u32), String> {
    let final_img = crop_and_cap_sprite(cell, pad, max_side, &out_path.display().to_string())?;
    let dims = final_img.dimensions();
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    final_img
        .save(out_path)
        .map_err(|e| format!("save {}: {e}", out_path.display()))?;
    Ok(dims)
}

fn find_best_split_y(img: &RgbaImage, y_min: u32, y_max: u32) -> u32 {
    let (w, h) = img.dimensions();
    if h == 0 {
        return 0;
    }
    let lo = y_min.min(h.saturating_sub(1));
    let hi = y_max.min(h.saturating_sub(1)).max(lo);
    let mut best_y = (lo + hi) / 2;
    let mut best_count = u32::MAX;
    for y in lo..=hi {
        let mut count = 0u32;
        for x in 0..w {
            if img.get_pixel(x, y)[3] > 8 {
                count += 1;
            }
        }
        if count < best_count {
            best_count = count;
            best_y = y;
        }
    }
    best_y
}

fn find_best_split_x(img: &RgbaImage, y0: u32, y1: u32, x_min: u32, x_max: u32) -> u32 {
    let (w, h) = img.dimensions();
    if w == 0 {
        return 0;
    }
    let lo = x_min.min(w.saturating_sub(1));
    let hi = x_max.min(w.saturating_sub(1)).max(lo);
    let mut best_x = (lo + hi) / 2;
    let mut best_count = u32::MAX;
    for x in lo..=hi {
        let mut count = 0u32;
        for y in y0..y1.min(h) {
            if img.get_pixel(x, y)[3] > 8 {
                count += 1;
            }
        }
        if count < best_count {
            best_count = count;
            best_x = x;
        }
    }
    best_x
}

fn parse_grid(grid: &str) -> Result<(u32, u32), String> {
    let lower = grid.trim().to_ascii_lowercase();
    let (c_str, r_str) = lower
        .split_once('x')
        .or_else(|| lower.split_once('*'))
        .ok_or_else(|| format!("Invalid grid '{grid}'. Expected format like '3x2' or '2x2'."))?;
    let cols: u32 = c_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid grid column count in '{grid}'"))?;
    let rows: u32 = r_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid grid row count in '{grid}'"))?;
    if cols == 0 || rows == 0 {
        return Err(format!("Grid dimensions must be positive: '{grid}'"));
    }
    Ok((cols, rows))
}

/// Slice an RGBA sprite sheet into `cols * rows` cells using low-alpha gutter search.
pub fn slice_grid_adaptive(img: &RgbaImage, cols: u32, rows: u32) -> Vec<RgbaImage> {
    let (w, h) = img.dimensions();
    let mut row_bounds = Vec::with_capacity(rows as usize + 1);
    row_bounds.push(0);
    for r in 1..rows {
        let nominal = (h as f32) * (r as f32) / (rows as f32);
        let band = (h as f32) * 0.12;
        let prev = *row_bounds.last().unwrap_or(&0);
        let max_allowed = h.saturating_sub(rows - r);
        let y_min = ((nominal - band).floor() as i64).max(prev as i64 + 1) as u32;
        let y_max = ((nominal + band).ceil() as u32).min(max_allowed).max(y_min);
        row_bounds.push(find_best_split_y(img, y_min, y_max));
    }
    row_bounds.push(h);

    let mut cells = Vec::with_capacity((cols * rows) as usize);
    for r in 0..rows as usize {
        let y0 = row_bounds[r];
        let y1 = row_bounds[r + 1];
        let mut col_bounds = Vec::with_capacity(cols as usize + 1);
        col_bounds.push(0);
        for c in 1..cols {
            let nominal = (w as f32) * (c as f32) / (cols as f32);
            let band = (w as f32) * 0.10;
            let prev = *col_bounds.last().unwrap_or(&0);
            let max_allowed = w.saturating_sub(cols - c);
            let x_min = ((nominal - band).floor() as i64).max(prev as i64 + 1) as u32;
            let x_max = ((nominal + band).ceil() as u32).min(max_allowed).max(x_min);
            col_bounds.push(find_best_split_x(img, y0, y1, x_min, x_max));
        }
        col_bounds.push(w);

        for c in 0..cols as usize {
            let x0 = col_bounds[c];
            let x1 = col_bounds[c + 1];
            cells.push(
                imageops::crop_imm(img, x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
                    .to_image(),
            );
        }
    }
    cells
}

fn split_pair_horizontal(cell: &RgbaImage) -> (RgbaImage, RgbaImage) {
    let (w, h) = cell.dimensions();
    let x_mid = find_best_split_x(cell, 0, h, (w as f32 * 0.35) as u32, (w as f32 * 0.65) as u32);
    (
        imageops::crop_imm(cell, 0, 0, x_mid, h).to_image(),
        imageops::crop_imm(cell, x_mid, 0, w - x_mid, h).to_image(),
    )
}

fn median_center_column_bounds<F>(w: u32, h: u32, alpha_at: F) -> Option<(u32, u32)>
where
    F: Fn(u32, u32) -> u8,
{
    if w == 0 || h == 0 {
        return None;
    }
    let cx = w / 2;
    let x0 = cx.saturating_sub(2);
    let x1 = (cx + 2).min(w - 1);
    let mut tops = Vec::with_capacity(5);
    let mut chins = Vec::with_capacity(5);
    for x in x0..=x1 {
        let mut top = None;
        let mut bot = None;
        for y in 0..h {
            if alpha_at(x, y) > 40 {
                if top.is_none() {
                    top = Some(y);
                }
                bot = Some(y);
            }
        }
        if let (Some(t), Some(b)) = (top, bot) {
            tops.push(t);
            chins.push(b);
        }
    }
    if tops.is_empty() {
        return None;
    }
    tops.sort_unstable();
    chins.sort_unstable();
    Some((tops[tops.len() / 2], chins[chins.len() / 2]))
}

fn measure_center_chin_y(img: &RgbaImage) -> Option<(u32, u32)> {
    let (w, h) = img.dimensions();
    median_center_column_bounds(w, h, |x, y| img.get_pixel(x, y)[3])
}

fn measure_loaded_chin_y(tex: &LoadedTexture) -> Option<u32> {
    if tex.rgba.len() < (tex.width * tex.height * 4) as usize {
        return None;
    }
    median_center_column_bounds(tex.width, tex.height, |x, y| {
        tex.rgba[((y * tex.width + x) * 4 + 3) as usize]
    })
    .map(|(_, chin)| chin)
}

#[derive(Clone, Copy)]
struct ChinRef {
    w: u32,
    h: u32,
    bw: u32,
    head_h: u32,
    chin_y: u32,
}

impl ChinRef {
    fn from_image(img: &RgbaImage) -> Result<Self, String> {
        let (w, h) = img.dimensions();
        let (_, _, bw, bh) =
            alpha_bbox(img, 8).ok_or_else(|| "Reference expression image is empty".to_string())?;
        let (top, chin_y) = measure_center_chin_y(img).unwrap_or((0, bh.saturating_sub(1)));
        Ok(Self {
            w,
            h,
            bw,
            head_h: chin_y.saturating_sub(top).max(1),
            chin_y,
        })
    }
}

fn align_expression_by_chin(cell: &RgbaImage, reference: ChinRef) -> Result<RgbaImage, String> {
    let (bx, by, bw, bh) =
        alpha_bbox(cell, 8).ok_or_else(|| "Empty expression cell".to_string())?;
    let cropped = imageops::crop_imm(cell, bx, by, bw, bh).to_image();
    let (cell_top, cell_chin) =
        measure_center_chin_y(&cropped).unwrap_or((0, bh.saturating_sub(1)));
    let cell_head_h = cell_chin.saturating_sub(cell_top).max(1);
    let mut scale = reference.head_h as f32 / cell_head_h as f32;
    if (bw as f32 * scale) > reference.bw as f32 * 1.04 {
        scale = (reference.bw as f32 * 1.04) / bw.max(1) as f32;
    }
    let nw = ((bw as f32 * scale).round() as u32).clamp(1, reference.w);
    let nh = ((bh as f32 * scale).round() as u32).clamp(1, reference.h);
    let resized = imageops::resize(&cropped, nw, nh, imageops::FilterType::Lanczos3);

    let scaled_chin_y = measure_center_chin_y(&resized)
        .map(|(_, c)| c)
        .unwrap_or_else(|| ((cell_chin as f32 * scale).round() as u32).min(nh.saturating_sub(1)));
    let ox = ((reference.w - nw) / 2) as i64;
    let oy = (reference.chin_y as i64 - scaled_chin_y as i64)
        .clamp(0, reference.h.saturating_sub(nh) as i64);

    let mut out = RgbaImage::new(reference.w, reference.h);
    imageops::overlay(&mut out, &resized, ox, oy);
    Ok(out)
}

fn synthesize_effort_plaque_to(
    hud_frame_src: &RgbaImage,
    out_path: &Path,
) -> Result<(u32, u32), String> {
    let hud_crop = if let Some(bb) = alpha_bbox(hud_frame_src, 8) {
        crop_with_padding(hud_frame_src, bb, 0)
    } else {
        hud_frame_src.clone()
    };
    let (sw, sh) = hud_crop.dimensions();
    let bw = 96u32;
    let bh = 34u32;
    let mut plaque = RgbaImage::new(bw, bh);
    if sw >= 24 && sh >= 24 {
        let sx1 = ((sw as f32) * 0.13).round() as u32;
        let sx2 = sw.saturating_sub(((sw as f32) * 0.13).round() as u32).max(sx1 + 1);
        let sy1 = ((sh as f32) * 0.15).round() as u32;
        let sy2 = sh.saturating_sub(((sh as f32) * 0.15).round() as u32).max(sy1 + 1);
        let c = 11u32;
        let sx_r = [(0, sx1), (sx1, sx2), (sx2, sw)];
        let sy_r = [(0, sy1), (sy1, sy2), (sy2, sh)];
        let dx_r = [(0, c), (c, bw - c), (bw - c, bw)];
        let dy_r = [(0, c), (c, bh - c), (bh - c, bh)];
        for r in 0..3 {
            for col in 0..3 {
                let (sxa, sxb) = sx_r[col];
                let (sya, syb) = sy_r[r];
                let (dxa, dxb) = dx_r[col];
                let (dya, dyb) = dy_r[r];
                if sxb <= sxa || syb <= sya || dxb <= dxa || dyb <= dya {
                    continue;
                }
                let patch =
                    imageops::crop_imm(&hud_crop, sxa, sya, sxb - sxa, syb - sya).to_image();
                let scaled = imageops::resize(
                    &patch,
                    dxb - dxa,
                    dyb - dya,
                    imageops::FilterType::Lanczos3,
                );
                imageops::replace(&mut plaque, &scaled, dxa as i64, dya as i64);
            }
        }
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    plaque
        .save(out_path)
        .map_err(|e| format!("save {}: {e}", out_path.display()))?;
    Ok((bw, bh))
}

fn is_skip_name(name: &str) -> bool {
    let t = name.trim();
    t.is_empty() || t == "_" || t.eq_ignore_ascii_case("skip")
}

fn normalize_out_rel(name: &str) -> String {
    let t = name.trim().trim_start_matches(['/', '\\']);
    let stem = t.strip_suffix(".png").unwrap_or(t);
    format!("{stem}.png")
}

fn is_hud_frame_name(name: &str) -> bool {
    let clean = name.trim().strip_suffix(".png").unwrap_or(name.trim());
    clean == "hud_frame" || clean.ends_with("/hud_frame") || clean.ends_with("\\hud_frame")
}

/// Cut an AI-generated green-screen grid into individual transparent PNG sprites.
pub fn run_cut_sheet(opts: &CutSheetOptions) -> Result<Vec<(String, u32, u32)>, String> {
    let (cols, rows) = parse_grid(&opts.grid)?;
    let expected = (cols * rows) as usize;
    if opts.names.len() != expected {
        return Err(format!(
            "Grid '{}' expects {} names (comma-separated), got {}",
            opts.grid,
            expected,
            opts.names.len()
        ));
    }

    let raw = image::open(&opts.input)
        .map_err(|e| format!("open {}: {e}", opts.input.display()))?;
    let rgba = chroma_key_to_rgba(&raw);
    let cells = slice_grid_adaptive(&rgba, cols, rows);

    let mut chin_ref = if let Some(ref_path) = &opts.align_chin_to {
        let ref_img = image::open(ref_path)
            .map_err(|e| format!("open chin reference {}: {e}", ref_path.display()))?
            .to_rgba8();
        Some(ChinRef::from_image(&ref_img)?)
    } else {
        None
    };

    let mut saved = Vec::new();
    let mut hud_frame_cell_idx: Option<usize> = None;

    for (idx, (cell, raw_name)) in cells.iter().zip(opts.names.iter()).enumerate() {
        let spec = raw_name.trim();
        if is_skip_name(spec) {
            continue;
        }

        if let Some((left_spec, right_spec)) = spec.split_once('+') {
            let (left_img, right_img) = split_pair_horizontal(cell);
            for (sub_spec, sub_img) in [(left_spec, left_img), (right_spec, right_img)] {
                if is_skip_name(sub_spec) {
                    continue;
                }
                let rel = normalize_out_rel(sub_spec);
                if is_hud_frame_name(sub_spec) {
                    hud_frame_cell_idx = Some(idx);
                }
                let out_path = opts.out_dir.join(&rel);
                let dims = save_sprite_with_optional_chin(
                    &sub_img,
                    &out_path,
                    &rel,
                    opts,
                    &mut chin_ref,
                )?;
                saved.push((rel, dims.0, dims.1));
            }
            continue;
        }

        if is_hud_frame_name(spec) {
            hud_frame_cell_idx = Some(idx);
        }
        let rel = normalize_out_rel(spec);
        let out_path = opts.out_dir.join(&rel);
        let dims = save_sprite_with_optional_chin(cell, &out_path, &rel, opts, &mut chin_ref)?;
        saved.push((rel, dims.0, dims.1));
    }

    if let Some(plaque_path) = &opts.out_plaque {
        let src_idx = hud_frame_cell_idx.or_else(|| (cells.len() == 1).then_some(0));
        let Some(idx) = src_idx else {
            return Err(
                "--out-plaque requested, but no cell was named 'hud_frame' (or single 1x1 cell)"
                    .into(),
            );
        };
        let (pw, ph) = synthesize_effort_plaque_to(&cells[idx], plaque_path)?;
        saved.push((plaque_path.display().to_string(), pw, ph));
    }

    Ok(saved)
}

fn save_sprite_with_optional_chin(
    cell: &RgbaImage,
    out_path: &Path,
    label: &str,
    opts: &CutSheetOptions,
    chin_ref: &mut Option<ChinRef>,
) -> Result<(u32, u32), String> {
    if let Some(reference) = *chin_ref {
        let aligned = align_expression_by_chin(cell, reference)?;
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        aligned
            .save(out_path)
            .map_err(|e| format!("save {}: {e}", out_path.display()))?;
        return Ok(aligned.dimensions());
    }

    if opts.align_chin_self {
        let canonical = crop_and_cap_sprite(cell, opts.pad, opts.max_dim, label)?;
        *chin_ref = Some(ChinRef::from_image(&canonical)?);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        canonical
            .save(out_path)
            .map_err(|e| format!("save {}: {e}", out_path.display()))?;
        return Ok(canonical.dimensions());
    }

    save_cropped_capped(cell, out_path, opts.pad, opts.max_dim)
}

/// Render an assembled multi-posture preview sheet (`preview_assembled.png`) for QA inspection.
pub fn run_render_preview(pack_dir: &Path, out_path: Option<&Path>) -> Result<PathBuf, String> {
    if !pack_dir.is_dir() {
        return Err(format!(
            "Pack directory does not exist: {}",
            pack_dir.display()
        ));
    }
    let src = PackSource::open(pack_dir)?;
    let manifest = load_pack_manifest(&src).ok();
    let rig_rel = crate::rig_schema::resolve_rig_rel(&src, manifest.as_ref());
    let raw_rig = src.read_to_string(&rig_rel)?;
    let rig: RigConfig = toml::from_str(&raw_rig)
        .map_err(|e| format!("parse {rig_rel}: {e}"))?;

    let final_out = out_path
        .map(PathBuf::from)
        .unwrap_or_else(|| pack_dir.join("preview_assembled.png"));
    render_preview(pack_dir, &rig, &final_out)?;
    Ok(final_out)
}

fn measure_alpha_bbox_and_area(tex: &LoadedTexture) -> Option<(u32, u32, u32, u32, u64)> {
    let w = tex.width;
    let h = tex.height;
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut area = 0u64;
    for y in 0..h {
        for x in 0..w {
            let a = tex.rgba[((y * w + x) * 4 + 3) as usize];
            if a > 16 {
                area += 1;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    if area == 0 {
        None
    } else {
        Some((min_x, min_y, max_x, max_y, area))
    }
}

fn compute_normalized_silhouette_iou(
    a: &LoadedTexture,
    a_bbox: (u32, u32, u32, u32),
    a_rw: f32,
    a_rh: f32,
    b: &LoadedTexture,
    b_bbox: (u32, u32, u32, u32),
    b_rw: f32,
    b_rh: f32,
) -> f32 {
    const GRID: usize = 48;
    let a_max = a_rw.max(a_rh).max(1e-3);
    let b_max = b_rw.max(b_rh).max(1e-3);
    let a_nw = a_rw / a_max;
    let a_nh = a_rh / a_max;
    let b_nw = b_rw / b_max;
    let b_nh = b_rh / b_max;
    let sample_mask = |tex: &LoadedTexture, bbox: (u32, u32, u32, u32), nw: f32, nh: f32, gx: usize, gy: usize| -> bool {
        let u = (gx as f32 + 0.5) / GRID as f32;
        let v = (gy as f32 + 0.5) / GRID as f32;
        let ox = (1.0 - nw) * 0.5;
        let oy = (1.0 - nh) * 0.5;
        if u < ox || u > ox + nw || v < oy || v > oy + nh {
            return false;
        }
        let lu = ((u - ox) / nw.max(1e-4)).clamp(0.0, 0.9999);
        let lv = ((v - oy) / nh.max(1e-4)).clamp(0.0, 0.9999);
        let bw = (bbox.2 - bbox.0 + 1) as f32;
        let bh = (bbox.3 - bbox.1 + 1) as f32;
        let sx = (bbox.0 as f32 + lu * bw).floor() as u32;
        let sy = (bbox.1 as f32 + lv * bh).floor() as u32;
        let sx = sx.min(tex.width.saturating_sub(1));
        let sy = sy.min(tex.height.saturating_sub(1));
        tex.rgba[((sy * tex.width + sx) * 4 + 3) as usize] > 16
    };
    let mut inter = 0u32;
    let mut uni = 0u32;
    for gy in 0..GRID {
        for gx in 0..GRID {
            let ma = sample_mask(a, a_bbox, a_nw, a_nh, gx, gy);
            let mb = sample_mask(b, b_bbox, b_nw, b_nh, gx, gy);
            if ma && mb {
                inter += 1;
            }
            if ma || mb {
                uni += 1;
            }
        }
    }
    if uni == 0 {
        1.0
    } else {
        inter as f32 / uni as f32
    }
}

fn is_anatomical_body_part(part_id: &str) -> bool {
    matches!(
        part_id,
        "tail"
            | "torso_outfit"
            | "sit_body"
            | "arm_left"
            | "arm_right"
            | "leg_left"
            | "leg_right"
            | "sit_leg_left"
            | "sit_leg_right"
    )
}

/// Validate a character pack (directory or `.zip` archive) for manifest, rig, textures, chin baseline, UI theme, and CFG dialogue.
pub fn run_validate_pack(pack_path: &Path) -> Result<String, String> {
    let src = PackSource::open(pack_path)?;
    let manifest = load_pack_manifest(&src)?;

    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if manifest.id.trim().is_empty() {
        errors.push("pack.toml: 'id' must not be empty".to_string());
    }
    if manifest.name.trim().is_empty() {
        errors.push("pack.toml: 'name' must not be empty".to_string());
    }
    if let Err(e) = src.load_rgba_image(&manifest.icon) {
        errors.push(format!("pack icon '{}': {e}", manifest.icon));
    }

    let mut assets = PuppetAssets::load_from_source(&src)?;
    if let Some(mesh) = &assets.mesh_assets {
        if !mesh.default_poses.contains_key("idle") {
            errors.push("mesh rig.json must define 'idle' pose".to_string());
        }
        for core_pose in ["writing", "reading", "running", "searching", "sleeping", "happy"] {
            if mesh.default_poses.contains_key(core_pose) {
                if let Err(e) = mesh.load_preview_image(core_pose, false) {
                    errors.push(format!("mesh pose '{core_pose}': {e}"));
                }
            } else {
                errors.push(format!("mesh rig.json missing core pose '{core_pose}'"));
            }
        }
    } else if assets.rig.expressions.is_empty() {
        errors.push("rig.toml: [expressions] must contain at least one expression".to_string());
    } else {
        if !assets.rig.expressions.contains_key("smile") {
            tracing::warn!("rig [expressions] has no 'smile' key; runtime will use fallback expression");
        }
        let mut ref_dims: Option<(u32, u32)> = None;
        let mut min_chin = u32::MAX;
        let mut max_chin = 0u32;
        let mut names: Vec<_> = assets.rig.expressions.keys().collect();
        names.sort();
        for name in names {
            let rel = &assets.rig.expressions[name];
            let Some(tex) = assets.textures.get(rel) else {
                errors.push(format!("missing decoded texture for expression '{name}': {rel}"));
                continue;
            };
            if let Some((rw, rh)) = ref_dims {
                if (tex.width, tex.height) != (rw, rh) {
                    errors.push(format!(
                        "expression '{name}' size {}x{} mismatches canonical {}x{}",
                        tex.width, tex.height, rw, rh
                    ));
                }
            } else {
                ref_dims = Some((tex.width, tex.height));
            }
            if let Some(chin_y) = measure_loaded_chin_y(tex) {
                min_chin = min_chin.min(chin_y);
                max_chin = max_chin.max(chin_y);
            } else {
                errors.push(format!(
                    "expression '{name}' has no opaque pixels along center column"
                ));
            }
        }
        if min_chin != u32::MAX && max_chin.saturating_sub(min_chin) > 4 {
            errors.push(format!(
                "expression chin baseline drift exceeds 4px (min={min_chin}, max={max_chin}); re-cut with --align-chin-self / --align-chin-to"
            ));
        }

        let mut base_parts_by_id: std::collections::HashMap<String, PartSpec> =
            std::collections::HashMap::new();
        for p in assets.rig.parts.iter().chain(assets.rig.sit_parts.iter()) {
            base_parts_by_id
                .entry(p.id.clone())
                .or_insert_with(|| p.clone());
        }

        let mut seen_outfit_ids = std::collections::HashSet::new();
        let outfits = assets.rig.outfits.clone();
        for outfit in &outfits {
            let oid = outfit.id.trim().to_ascii_lowercase();
            if oid.is_empty() || matches!(oid.as_str(), "auto" | "default") {
                errors.push(format!(
                    "[[outfits]]: invalid or reserved outfit id '{}'",
                    outfit.id
                ));
                continue;
            }
            if !seen_outfit_ids.insert(oid.clone()) {
                errors.push(format!("[[outfits]]: duplicate outfit id '{}'", outfit.id));
                continue;
            }
            if outfit.name.trim().is_empty() {
                errors.push(format!("[[outfits]] '{}': 'name' must not be empty", outfit.id));
            }
            if let Err(e) = assets.ensure_outfit_loaded(&outfit.id) {
                errors.push(format!("[[outfits]] '{}' texture load error: {e}", outfit.id));
                continue;
            }
            let mut o_part_keys: Vec<_> = outfit.parts.keys().collect();
            o_part_keys.sort();
            for part_id in o_part_keys {
                let Some(base_part) = base_parts_by_id.get(part_id) else {
                    errors.push(format!(
                        "outfit '{}' [parts] references unknown part id '{part_id}'",
                        outfit.id
                    ));
                    continue;
                };
                if !is_anatomical_body_part(part_id) {
                    continue;
                }
                let rel = &outfit.parts[part_id];
                let (Some(base_tex), Some(out_tex)) = (
                    assets.textures.get(&base_part.texture),
                    assets.textures.get(rel),
                ) else {
                    continue;
                };
                let Some((b_min_x, b_min_y, b_max_x, b_max_y, b_area)) =
                    measure_alpha_bbox_and_area(base_tex)
                else {
                    continue;
                };
                let Some((o_min_x, o_min_y, o_max_x, o_max_y, o_area)) =
                    measure_alpha_bbox_and_area(out_tex)
                else {
                    errors.push(format!(
                        "outfit '{}' part '{part_id}' ({rel}) has no opaque pixels",
                        outfit.id
                    ));
                    continue;
                };
                let base_bw = (b_max_x - b_min_x + 1) as f32;
                let base_bh = (b_max_y - b_min_y + 1) as f32;
                let out_bw = (o_max_x - o_min_x + 1) as f32;
                let out_bh = (o_max_y - o_min_y + 1) as f32;
                let base_sy = base_part.scale_y.unwrap_or(base_part.scale);
                let out_xf = assets.rig.resolved_part_transform(base_part, &outfit.id);
                let base_rw = base_bw * base_part.scale;
                let base_rh = base_bh * base_sy;
                let out_rw = out_bw * out_xf.scale;
                let out_rh = out_bh * out_xf.scale_y;
                let w_ratio = out_rw / base_rw.max(1e-3);
                let h_ratio = out_rh / base_rh.max(1e-3);
                let aspect_ratio = (out_rw / out_rh.max(1e-3)) / (base_rw / base_rh.max(1e-3)).max(1e-3);
                let base_eff_area = b_area as f32 * base_part.scale * base_sy;
                let out_eff_area = o_area as f32 * out_xf.scale * out_xf.scale_y;
                let area_ratio = out_eff_area / base_eff_area.max(1e-3);
                let iou = compute_normalized_silhouette_iou(
                    base_tex,
                    (b_min_x, b_min_y, b_max_x, b_max_y),
                    base_rw,
                    base_rh,
                    out_tex,
                    (o_min_x, o_min_y, o_max_x, o_max_y),
                    out_rw,
                    out_rh,
                );
                let severe_dim = !(0.65..=1.35).contains(&w_ratio)
                    || !(0.65..=1.35).contains(&h_ratio)
                    || !(0.65..=1.35).contains(&aspect_ratio);
                let severe_area = !(0.50..=1.50).contains(&area_ratio);
                if severe_dim || severe_area {
                    errors.push(format!(
                        "outfit '{}' part '{part_id}' proportion out of bounds vs base (w={w_ratio:.2}x, h={h_ratio:.2}x, aspect={aspect_ratio:.2}x, area={area_ratio:.2}x, iou={iou:.2})",
                        outfit.id
                    ));
                } else {
                    let warn_dim = !(0.85..=1.15).contains(&w_ratio)
                        || !(0.85..=1.15).contains(&h_ratio)
                        || !(0.85..=1.15).contains(&aspect_ratio)
                        || !(0.85..=1.15).contains(&area_ratio);
                    if warn_dim || iou < 0.50 {
                        let msg = format!(
                            "outfit '{}' part '{part_id}' proportion drift (w={w_ratio:.2}x, h={h_ratio:.2}x, aspect={aspect_ratio:.2}x, area={area_ratio:.2}x, iou={iou:.2})",
                            outfit.id
                        );
                        tracing::warn!("{msg}");
                        warnings.push(msg);
                    }
                }
            }
            let mut o_ov_keys: Vec<_> = outfit.part_overrides.keys().collect();
            o_ov_keys.sort();
            for ov_id in o_ov_keys {
                if !base_parts_by_id.contains_key(ov_id) {
                    errors.push(format!(
                        "outfit '{}' [part_overrides] references unknown part id '{ov_id}'",
                        outfit.id
                    ));
                }
            }
            let mut o_pose_keys: Vec<_> = outfit.poses.keys().collect();
            o_pose_keys.sort();
            for pose_id in o_pose_keys {
                if pose_id.starts_with("side_peek") {
                    continue;
                }
                let rel = &outfit.poses[pose_id];
                if let Some(tex) = assets.textures.get(rel) {
                    if let Some((min_x, _min_y, max_x, _max_y, _area)) =
                        measure_alpha_bbox_and_area(tex)
                    {
                        let left_margin = min_x as i32;
                        let right_margin = tex.width.saturating_sub(1).saturating_sub(max_x) as i32;
                        if (left_margin - right_margin).abs() > 16 {
                            let msg = format!(
                                "outfit '{}' pose '{pose_id}' asymmetric horizontal margins (left={left_margin}px, right={right_margin}px)",
                                outfit.id
                            );
                            tracing::warn!("{msg}");
                            warnings.push(msg);
                        }
                    }
                }
            }
            let mut o_min_chin = u32::MAX;
            let mut o_max_chin = 0u32;
            let mut o_exprs: Vec<_> = outfit.expressions.keys().collect();
            o_exprs.sort();
            for ename in o_exprs {
                let rel = &outfit.expressions[ename];
                if let Some(tex) = assets.textures.get(rel) {
                    if let Some((rw, rh)) = ref_dims {
                        if (tex.width, tex.height) != (rw, rh) {
                            errors.push(format!(
                                "outfit '{}' expression '{}' size {}x{} mismatches canonical {}x{}",
                                outfit.id, ename, tex.width, tex.height, rw, rh
                            ));
                        }
                    }
                    if let Some(chin_y) = measure_loaded_chin_y(tex) {
                        o_min_chin = o_min_chin.min(chin_y);
                        o_max_chin = o_max_chin.max(chin_y);
                    } else {
                        errors.push(format!(
                            "outfit '{}' expression '{}' has no opaque pixels along center column",
                            outfit.id, ename
                        ));
                    }
                }
            }
            if o_min_chin != u32::MAX && o_max_chin.saturating_sub(o_min_chin) > 4 {
                errors.push(format!(
                    "outfit '{}' expression chin baseline drift exceeds 4px (min={o_min_chin}, max={o_max_chin})",
                    outfit.id
                ));
            }
            if let Some(theme) = &outfit.ui_theme {
                let color_fields = [
                    ("bubble_text", theme.bubble_text.as_deref()),
                    ("bubble_tail_fill", theme.bubble_tail_fill.as_deref()),
                    ("bubble_tail_border", theme.bubble_tail_border.as_deref()),
                    ("hud_title", theme.hud_title.as_deref()),
                    ("hud_primary", theme.hud_primary.as_deref()),
                    ("hud_secondary", theme.hud_secondary.as_deref()),
                    ("hud_status_active", theme.hud_status_active.as_deref()),
                    ("hud_ctx_accent", theme.hud_ctx_accent.as_deref()),
                    ("hud_quota_accent", theme.hud_quota_accent.as_deref()),
                    ("accent_border", theme.accent_border.as_deref()),
                    ("menu_tile_bg", theme.menu_tile_bg.as_deref()),
                    ("menu_tile_hover", theme.menu_tile_hover.as_deref()),
                    ("menu_tile_active", theme.menu_tile_active.as_deref()),
                    ("menu_text", theme.menu_text.as_deref()),
                    ("ring_ctx", theme.ring_ctx.as_deref()),
                    ("ring_cache", theme.ring_cache.as_deref()),
                    ("ring_quota", theme.ring_quota.as_deref()),
                    ("ring_warn", theme.ring_warn.as_deref()),
                    ("ring_crit", theme.ring_crit.as_deref()),
                ];
                for (field, val_opt) in color_fields {
                    if let Some(hex) = val_opt {
                        if parse_hex_rgba(hex).is_none() {
                            errors.push(format!(
                                "outfit '{}' [ui_theme].{field} invalid hex '{hex}' (expected #RRGGBB or #RRGGBBAA)",
                                outfit.id
                            ));
                        }
                    }
                }
            }
        }
    }

    let mut ui_checked = 0usize;
    if let Some(ui) = &assets.rig.ui {
        let required = [
            ("bubble_frame", &ui.bubble_frame),
            ("hud_frame", &ui.hud_frame),
            ("menu_frame", &ui.menu_frame),
            ("icon_pat", &ui.icon_pat),
            ("icon_agy", &ui.icon_agy),
            ("icon_hud", &ui.icon_hud),
            ("icon_sleep", &ui.icon_sleep),
        ];
        for (field, rel) in required {
            if let Err(e) = src.load_rgba_image(rel) {
                errors.push(format!("[ui].{field} '{rel}': {e}"));
            } else {
                ui_checked += 1;
            }
        }
        let optional = [
            ("icon_stay", ui.icon_stay.as_deref()),
            ("badge_effort_frame", ui.badge_effort_frame.as_deref()),
            ("status_working", ui.status_working.as_deref()),
            ("status_done", ui.status_done.as_deref()),
            ("status_wait", ui.status_wait.as_deref()),
        ];
        for (field, rel_opt) in optional {
            if let Some(rel) = rel_opt {
                if let Err(e) = src.load_rgba_image(rel) {
                    errors.push(format!("[ui].{field} '{rel}': {e}"));
                } else {
                    ui_checked += 1;
                }
            }
        }
        if let Some(theme) = &ui.theme {
            let color_fields = [
                ("bubble_text", theme.bubble_text.as_deref()),
                ("bubble_tail_fill", theme.bubble_tail_fill.as_deref()),
                ("bubble_tail_border", theme.bubble_tail_border.as_deref()),
                ("hud_title", theme.hud_title.as_deref()),
                ("hud_primary", theme.hud_primary.as_deref()),
                ("hud_secondary", theme.hud_secondary.as_deref()),
                ("hud_status_active", theme.hud_status_active.as_deref()),
                ("hud_ctx_accent", theme.hud_ctx_accent.as_deref()),
                ("hud_quota_accent", theme.hud_quota_accent.as_deref()),
                ("accent_border", theme.accent_border.as_deref()),
                ("menu_tile_bg", theme.menu_tile_bg.as_deref()),
                ("menu_tile_hover", theme.menu_tile_hover.as_deref()),
                ("menu_tile_active", theme.menu_tile_active.as_deref()),
                ("menu_text", theme.menu_text.as_deref()),
                ("ring_ctx", theme.ring_ctx.as_deref()),
                ("ring_cache", theme.ring_cache.as_deref()),
                ("ring_quota", theme.ring_quota.as_deref()),
                ("ring_warn", theme.ring_warn.as_deref()),
                ("ring_crit", theme.ring_crit.as_deref()),
            ];
            for (field, val_opt) in color_fields {
                if let Some(hex) = val_opt {
                    if parse_hex_rgba(hex).is_none() {
                        errors.push(format!(
                            "[ui.theme].{field} invalid hex '{hex}' (expected #RRGGBB or #RRGGBBAA)"
                        ));
                    }
                }
            }
        }
    }

    let mut dialogue_paths = Vec::new();
    for rel in manifest.dialogue_candidates(crate::i18n::Lang::Zh) {
        if src.exists(&rel) {
            dialogue_paths.push(rel);
        } else {
            errors.push(format!("pack.toml dialogue file missing: '{rel}'"));
        }
    }

    let mut dialogue_rules = 0usize;
    let mut validated_corpora = 0usize;
    for rel in &dialogue_paths {
        match src.read_to_string(rel) {
            Ok(raw) => match toml::from_str::<CorpusFile>(&raw) {
                Ok(corpus) => match corpus.compile() {
                    Ok(compiled) => {
                        dialogue_rules += compiled.rules.len();
                        validated_corpora += 1;
                    }
                    Err(e) => errors.push(format!("dialogue '{rel}' AST validation failed: {e}")),
                },
                Err(e) => errors.push(format!("parse dialogue '{rel}': {e}")),
            },
            Err(e) => errors.push(format!("read dialogue '{rel}': {e}")),
        }
    }

    if !errors.is_empty() {
        return Err(format!(
            "Pack validation failed for '{}' ({}):\n- {}",
            manifest.id,
            pack_path.display(),
            errors.join("\n- ")
        ));
    }

    if let Some(mesh) = &assets.mesh_assets {
        return Ok(format!(
            "OK: pack '{}' ({}) — mesh rig ({} default poses, {} winter poses), {} ui textures, {} dialogue corpora ({} rules)",
            manifest.id,
            manifest.name,
            mesh.default_poses.len(),
            mesh.winter_poses.len(),
            ui_checked,
            validated_corpora,
            dialogue_rules,
        ));
    }

    let warn_suffix = if warnings.is_empty() {
        String::new()
    } else {
        format!(" [{} warnings: {}]", warnings.len(), warnings.join("; "))
    };
    Ok(format!(
        "OK: pack '{}' ({}) — {} parts, {} sit_parts, {} expressions, {} poses, {} props, {} outfits, {} ui textures, {} dialogue corpora ({} rules){warn_suffix}",
        manifest.id,
        manifest.name,
        assets.rig.parts.len(),
        assets.rig.sit_parts.len(),
        assets.rig.expressions.len(),
        assets.rig.poses.len(),
        assets.rig.props.len(),
        assets.rig.outfits.len(),
        ui_checked,
        validated_corpora,
        dialogue_rules,
    ))
}

fn draw_checkerboard(w: u32, h: u32) -> RgbaImage {
    let mut bg = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let dark = ((x / 16) + (y / 16)) % 2 == 0;
            let c = if dark { 212 } else { 236 };
            bg.put_pixel(x, y, Rgba([c, c, c + 6, 255]));
        }
    }
    bg
}

fn render_parts_into_slot(
    canvas: &mut RgbaImage,
    out_dir: &Path,
    bones: &BonesConfig,
    parts: &[PartSpec],
    offset_x: f32,
    offset_y: f32,
) -> Result<(), String> {
    let mut sorted = parts.to_vec();
    sorted.sort_by_key(|p| p.z_order);

    for part in &sorted {
        let tex_path = out_dir.join(&part.texture);
        let sprite = image::open(&tex_path)
            .map_err(|e| format!("open {}: {e}", tex_path.display()))?
            .to_rgba8();
        let (sw, sh) = sprite.dimensions();
        let sy = part.scale_y.unwrap_or(part.scale);
        let rw = ((sw as f32) * part.scale).round().max(1.0) as u32;
        let rh = ((sh as f32) * sy).round().max(1.0) as u32;
        let resized = imageops::resize(&sprite, rw, rh, imageops::FilterType::Lanczos3);

        let bone_origin = PuppetAssets::bone_origin_for(bones, part.parent);
        let pivot_x = offset_x + bone_origin[0] + part.offset[0] - 256.0;
        let pivot_y = offset_y + bone_origin[1] + part.offset[1] - 256.0;
        blit_alpha_rotated(
            canvas,
            &resized,
            pivot_x,
            pivot_y,
            part.anchor[0] * rw as f32,
            part.anchor[1] * rh as f32,
            part.base_angle_deg.to_radians(),
        );
    }
    Ok(())
}

fn render_preview(out_dir: &Path, rig: &RigConfig, out_path: &Path) -> Result<(), String> {
    let mut canvas = draw_checkerboard(1680, 560);

    if let Some(mesh_cfg) = &rig.mesh_rig {
        let src = PackSource::open(out_dir)?;
        let mesh = crate::puppet::mesh_rig::MeshRigAssets::load(&src, mesh_cfg.clone())?;
        let preview_slots = [
            ("idle", false, 180),
            ("writing", false, 490),
            ("searching", false, 800),
            ("happy", false, 1110),
            ("idle", true, 1450),
        ];
        for (pose_name, winter, cx) in preview_slots {
            if let Ok(img) = mesh.load_preview_image(pose_name, winter) {
                let (pw, ph) = img.dimensions();
                let s = 260.0 / ph.max(1) as f32;
                let rw = ((pw as f32) * s).round().max(1.0) as u32;
                let rh = ((ph as f32) * s).round().max(1.0) as u32;
                let resized = imageops::resize(&img, rw, rh, imageops::FilterType::Lanczos3);
                blit_alpha(&mut canvas, &resized, cx - (rw as i32) / 2, 368 - rh as i32);
            }
        }
    } else {
        render_parts_into_slot(&mut canvas, out_dir, &rig.bones, &rig.parts, 180.0, 275.0)?;
        if let Some(sb) = &rig.sit_bones {
            if !rig.sit_parts.is_empty() {
                render_parts_into_slot(&mut canvas, out_dir, sb, &rig.sit_parts, 490.0, 275.0)?;
            }
        }

        for (name, cx) in [
            ("drag", 790),
            ("lie_window", 1110),
            ("sleep_corner", 1450),
        ] {
            if let Some(pose) = rig.poses.get(name) {
                let pimg = image::open(out_dir.join(&pose.texture))
                    .map_err(|e| format!("open pose {name}: {e}"))?
                    .to_rgba8();
                let (pw, ph) = pimg.dimensions();
                let rw = ((pw as f32) * pose.scale).round().max(1.0) as u32;
                let rh = ((ph as f32) * pose.scale).round().max(1.0) as u32;
                let resized = imageops::resize(&pimg, rw, rh, imageops::FilterType::Lanczos3);
                let ox = cx - ((rw as f32) * pose.anchor[0]).round() as i32;
                let oy = 368 - ((rh as f32) * pose.anchor[1]).round() as i32;
                blit_alpha(&mut canvas, &resized, ox, oy);
            }
        }
    }

    if let Some(ui) = &rig.ui {
        for (rel, cx, cy, target_w) in [
            (&ui.bubble_frame, 1080, 470, 175.0),
            (&ui.hud_frame, 1280, 470, 175.0),
            (&ui.menu_frame, 1460, 470, 130.0),
            (&ui.icon_pat, 1565, 435, 32.0),
            (&ui.icon_agy, 1605, 435, 32.0),
            (&ui.icon_hud, 1565, 475, 32.0),
            (&ui.icon_sleep, 1605, 475, 32.0),
        ] {
            let img = image::open(out_dir.join(rel))
                .map_err(|e| format!("open ui {rel}: {e}"))?
                .to_rgba8();
            let (w, h) = img.dimensions();
            let s = target_w / w as f32;
            let rw = ((w as f32) * s).round().max(1.0) as u32;
            let rh = ((h as f32) * s).round().max(1.0) as u32;
            let resized = imageops::resize(&img, rw, rh, imageops::FilterType::Lanczos3);
            blit_alpha(&mut canvas, &resized, cx - (rw as i32) / 2, cy - (rh as i32) / 2);
        }
        for (rel_opt, cx, cy, target_w) in [
            (ui.badge_effort_frame.as_deref(), 1595, 514, 72.0),
            (ui.status_working.as_deref(), 1644, 435, 28.0),
            (ui.status_done.as_deref(), 1644, 470, 28.0),
            (ui.status_wait.as_deref(), 1644, 505, 28.0),
        ] {
            if let Some(rel) = rel_opt {
                let img = image::open(out_dir.join(rel))
                    .map_err(|e| format!("open ui {rel}: {e}"))?
                    .to_rgba8();
                let (w, h) = img.dimensions();
                let s = target_w / w as f32;
                let rw = ((w as f32) * s).round().max(1.0) as u32;
                let rh = ((h as f32) * s).round().max(1.0) as u32;
                let resized = imageops::resize(&img, rw, rh, imageops::FilterType::Lanczos3);
                blit_alpha(&mut canvas, &resized, cx - (rw as i32) / 2, cy - (rh as i32) / 2);
            }
        }
    }

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    canvas
        .save(out_path)
        .map_err(|e| format!("save {}: {e}", out_path.display()))?;
    Ok(())
}

fn blit_alpha_rotated(
    dst: &mut ImageBuffer<Rgba<u8>, Vec<u8>>,
    src: &RgbaImage,
    pivot_dst_x: f32,
    pivot_dst_y: f32,
    pivot_src_x: f32,
    pivot_src_y: f32,
    angle_rad: f32,
) {
    if angle_rad.abs() < 1e-4 {
        let ox = (pivot_dst_x - pivot_src_x).round() as i32;
        let oy = (pivot_dst_y - pivot_src_y).round() as i32;
        blit_alpha(dst, src, ox, oy);
        return;
    }
    let (dw, dh) = dst.dimensions();
    let (sw, sh) = src.dimensions();
    let cos_a = angle_rad.cos();
    let sin_a = angle_rad.sin();
    let max_r = (sw.max(sh) as f32) * 1.5;
    let x0 = ((pivot_dst_x - max_r).floor() as i32).max(0);
    let x1 = ((pivot_dst_x + max_r).ceil() as i32).min(dw as i32 - 1);
    let y0 = ((pivot_dst_y - max_r).floor() as i32).max(0);
    let y1 = ((pivot_dst_y + max_r).ceil() as i32).min(dh as i32 - 1);

    for dy in y0..=y1 {
        for dx in x0..=x1 {
            let rx = dx as f32 - pivot_dst_x;
            let ry = dy as f32 - pivot_dst_y;
            let sx = (rx * cos_a + ry * sin_a + pivot_src_x).round() as i32;
            let sy = (-rx * sin_a + ry * cos_a + pivot_src_y).round() as i32;
            if sx < 0 || sy < 0 || sx >= sw as i32 || sy >= sh as i32 {
                continue;
            }
            let sp = src.get_pixel(sx as u32, sy as u32);
            let a = sp[3] as f32 / 255.0;
            if a <= 0.001 {
                continue;
            }
            let dp = dst.get_pixel(dx as u32, dy as u32);
            let inv = 1.0 - a;
            let r = (sp[0] as f32 * a + dp[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            let g = (sp[1] as f32 * a + dp[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            let b = (sp[2] as f32 * a + dp[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            dst.put_pixel(dx as u32, dy as u32, Rgba([r, g, b, 255]));
        }
    }
}

fn blit_alpha(dst: &mut ImageBuffer<Rgba<u8>, Vec<u8>>, src: &RgbaImage, ox: i32, oy: i32) {
    let (dw, dh) = dst.dimensions();
    let (sw, sh) = src.dimensions();
    for sy in 0..sh {
        let dy = oy + sy as i32;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        for sx in 0..sw {
            let dx = ox + sx as i32;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let sp = src.get_pixel(sx, sy);
            let a = sp[3] as f32 / 255.0;
            if a <= 0.001 {
                continue;
            }
            let dp = dst.get_pixel(dx as u32, dy as u32);
            let inv = 1.0 - a;
            let r = (sp[0] as f32 * a + dp[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            let g = (sp[1] as f32 * a + dp[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            let b = (sp[2] as f32 * a + dp[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            dst.put_pixel(dx as u32, dy as u32, Rgba([r, g, b, 255]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_both_bundled_zip_packs() {
        let packs_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("packs");
        for name in [
            "gemini-chibi.zip",
            "wuning-silver-palace.zip",
        ] {
            let zip_path = packs_dir.join(name);
            let summary = run_validate_pack(&zip_path)
                .unwrap_or_else(|e| panic!("bundled pack {name} failed validation: {e}"));
            assert!(
                summary.starts_with("OK: pack '"),
                "unexpected summary for {name}: {summary}"
            );
        }
    }

    #[test]
    fn cut_sheet_slices_and_splits_pairs_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_cut_sdk_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let sheet_path = dir.join("raw_2x2.png");
        let mut sheet = RgbaImage::from_pixel(240, 240, Rgba([0, 255, 0, 255]));
        // Top-left cell (0..120, 0..120): single red sprite
        for y in 20..90 {
            for x in 20..90 {
                sheet.put_pixel(x, y, Rgba([220, 40, 40, 255]));
            }
        }
        // Top-right cell (120..240, 0..120): left+right blue/purple pair
        for y in 25..95 {
            for x in 135..165 {
                sheet.put_pixel(x, y, Rgba([40, 90, 220, 255]));
            }
            for x in 195..225 {
                sheet.put_pixel(x, y, Rgba([180, 70, 220, 255]));
            }
        }
        // Bottom-right cell (120..240, 120..240): amber hud frame
        for y in 140..220 {
            for x in 140..220 {
                sheet.put_pixel(x, y, Rgba([230, 180, 90, 255]));
            }
        }
        sheet.save(&sheet_path).unwrap();

        let out_dir = dir.join("out");
        let plaque_path = out_dir.join("ui").join("badge_effort_frame.png");
        let opts = CutSheetOptions {
            input: sheet_path,
            out_dir: out_dir.clone(),
            grid: "2x2".into(),
            names: vec![
                "parts/red".into(),
                "parts/arm_left+parts/arm_right".into(),
                "_".into(),
                "ui/hud_frame".into(),
            ],
            max_dim: None,
            pad: 2,
            align_chin_self: false,
            align_chin_to: None,
            out_plaque: Some(plaque_path.clone()),
        };

        let saved = run_cut_sheet(&opts).expect("run_cut_sheet should succeed");
        assert_eq!(saved.len(), 5);
        for rel in [
            "parts/red.png",
            "parts/arm_left.png",
            "parts/arm_right.png",
            "ui/hud_frame.png",
        ] {
            let img = image::open(out_dir.join(rel)).unwrap().to_rgba8();
            assert_eq!(img.get_pixel(0, 0)[3], 0, "{rel} border pad must be transparent");
            assert!(
                img.pixels().any(|p| p[3] > 200),
                "{rel} must contain opaque sprite pixels"
            );
        }
        let plaque = image::open(&plaque_path).unwrap().to_rgba8();
        assert_eq!(plaque.dimensions(), (96, 34));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn blend_blink_preserves_outer_pixels_and_alpha() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_blend_blink_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let base_path = dir.join("base.png");
        let edited_path = dir.join("edited.png");
        let out_path = dir.join("out.png");

        let mut base = RgbaImage::from_pixel(100, 100, Rgba([100, 120, 200, 255]));
        for y in 0..10 {
            for x in 0..100 {
                base.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            }
        }
        base.save(&base_path).unwrap();

        let edited = RgbaImage::from_pixel(100, 100, Rgba([240, 80, 90, 255]));
        edited.save(&edited_path).unwrap();

        let summary = run_blend_blink(&base_path, &edited_path, &out_path, 0.30, 0.70, 0.30, 0.50)
            .expect("blend_blink should succeed");
        assert!(summary.contains("100x100"));

        let out = image::open(&out_path).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (100, 100));
        // Outer corner untouched
        assert_eq!(*out.get_pixel(5, 80), *base.get_pixel(5, 80));
        // Transparent top row preserves exact alpha 0
        assert_eq!(out.get_pixel(50, 2)[3], 0);
        // Center of eye box switched cleanly to edited color
        assert_eq!(*out.get_pixel(50, 40), Rgba([240, 80, 90, 255]));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_pack_flags_out_of_proportion_outfit_part() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_validate_outfit_prop_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("parts")).unwrap();
        fs::create_dir_all(dir.join("expressions")).unwrap();
        fs::create_dir_all(dir.join("outfits/bloated/parts")).unwrap();

        let icon = RgbaImage::from_pixel(32, 32, Rgba([120, 120, 220, 255]));
        icon.save(dir.join("icon.png")).unwrap();

        let mut expr = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        for y in 8..58 {
            for x in 12..52 {
                expr.put_pixel(x, y, Rgba([255, 220, 200, 255]));
            }
        }
        expr.save(dir.join("expressions/smile.png")).unwrap();

        let mut base_tail = RgbaImage::from_pixel(200, 80, Rgba([0, 0, 0, 0]));
        for y in 20..60 {
            for x in 10..190 {
                base_tail.put_pixel(x, y, Rgba([150, 130, 240, 255]));
            }
        }
        base_tail.save(dir.join("parts/tail.png")).unwrap();

        let mut bad_tail = RgbaImage::from_pixel(200, 170, Rgba([0, 0, 0, 0]));
        for y in 10..160 {
            for x in 10..190 {
                bad_tail.put_pixel(x, y, Rgba([240, 100, 180, 255]));
            }
        }
        bad_tail
            .save(dir.join("outfits/bloated/parts/tail.png"))
            .unwrap();

        fs::write(
            dir.join("pack.toml"),
            r#"id = "test-outfit-prop"
name = "Test Outfit"
version = "0.1.0"
author = "tester"
rig = "rig.toml"
icon = "icon.png"
"#,
        )
        .unwrap();
        fs::write(
            dir.join("rig.toml"),
            r#"version = 2
canvas_width = 512.0
canvas_height = 512.0

[bones]
root_pos = [256.0, 300.0]
torso_offset = [0.0, 0.0]
head_offset = [0.0, -40.0]

[[parts]]
id = "tail"
texture = "parts/tail.png"
parent = "torso"
z_order = 10
anchor = [0.85, 0.55]
offset = [-24.0, 52.0]
scale = 0.36
anim_role = "tail"

[[parts]]
id = "head_plate"
texture = "expressions/smile.png"
parent = "head"
z_order = 70
anchor = [0.5, 0.96]
offset = [0.0, 0.0]
scale = 0.55
is_expression_plate = true
anim_role = "head"

[expressions]
smile = "expressions/smile.png"

[[outfits]]
id = "bloated"
name = "Bloated"

[outfits.parts]
tail = "outfits/bloated/parts/tail.png"
"#,
        )
        .unwrap();

        let err = run_validate_pack(&dir).expect_err("bloated outfit tail must fail validation");
        assert!(
            err.contains("proportion out of bounds") && err.contains("tail"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
