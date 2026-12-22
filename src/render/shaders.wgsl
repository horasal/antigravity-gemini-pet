struct Globals {
    viewport: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> u_globals: Globals;

@group(1) @binding(0)
var t_tex: texture_2d<f32>;
@group(1) @binding(1)
var s_tex: sampler;

struct QuadIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct QuadOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

fn to_ndc(px: vec2<f32>) -> vec2<f32> {
    let x = (px.x / max(u_globals.viewport.x, 1.0)) * 2.0 - 1.0;
    let y = 1.0 - (px.y / max(u_globals.viewport.y, 1.0)) * 2.0;
    return vec2<f32>(x, y);
}

@vertex
fn vs_quad(in: QuadIn) -> QuadOut {
    var out: QuadOut;
    out.clip_pos = vec4<f32>(to_ndc(in.pos), 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

@fragment
fn fs_quad(in: QuadOut) -> @location(0) vec4<f32> {
    let s = textureSample(t_tex, s_tex, in.uv);
    // Input texture is premultiplied RGBA; scale cleanly by tint + alpha
    return vec4<f32>(s.rgb * in.color.rgb * in.color.a, s.a * in.color.a);
}

@fragment
fn fs_mesh(in: QuadOut) -> @location(0) vec4<f32> {
    // Negative mipmap LOD bias preserves crisp line art when downscaling painted mesh poses
    let s = textureSampleBias(t_tex, s_tex, in.uv, -0.75);
    return vec4<f32>(s.rgb * in.color.rgb * in.color.a, s.a * in.color.a);
}

// ============================================================================
// Procedural SDF Dual-Track Ring Shader
// ============================================================================

struct RingIn {
    @location(0) pos: vec2<f32>,
    @location(1) local_uv: vec2<f32>,
    @location(2) params: vec4<f32>,   // x=progress, y=sub_progress, z=radius_norm, w=thick_norm
    @location(3) color_a: vec4<f32>,  // main ring color
    @location(4) color_b: vec4<f32>,  // inner sub-ring color
};

struct RingOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) params: vec4<f32>,
    @location(2) color_a: vec4<f32>,
    @location(3) color_b: vec4<f32>,
};

@vertex
fn vs_ring(in: RingIn) -> RingOut {
    var out: RingOut;
    out.clip_pos = vec4<f32>(to_ndc(in.pos), 0.0, 1.0);
    out.local_uv = in.local_uv;
    out.params = in.params;
    out.color_a = in.color_a;
    out.color_b = in.color_b;
    return out;
}

@fragment
fn fs_ring(in: RingOut) -> @location(0) vec4<f32> {
    let r = length(in.local_uv);
    let radius = in.params.z;
    let half_t = in.params.w * 0.5;
    let progress = clamp(in.params.x, 0.0, 1.0);
    let sub_progress = clamp(in.params.y, 0.0, 1.0);

    // Clockwise angle [0..1] starting at 12 o'clock
    let raw_ang = atan2(in.local_uv.x, -in.local_uv.y);
    let theta = select(raw_ang, raw_ang + 6.2831853, raw_ang < 0.0) / 6.2831853;

    let aa = 0.028;

    // Hollow SDF ring track so the HUD card background and centered % text shine cleanly underneath
    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;

    // Main outer track (scaled by color_a.a so fading HUD leaves zero ghost ring)
    let vis = clamp(in.color_a.a, 0.0, 1.0);
    let d_outer = abs(r - radius) - half_t;
    let track_alpha = (1.0 - smoothstep(-aa, aa, d_outer)) * 0.42 * vis;
    let track_col = vec3<f32>(0.22, 0.20, 0.38);
    out_rgb = out_rgb * (1.0 - track_alpha) + track_col * track_alpha;
    out_a = track_alpha + out_a * (1.0 - track_alpha);

    // Main progress arc + soft SDF glow
    let in_arc = step(theta, progress) * step(0.002, progress);
    let glow = exp(-max(d_outer, 0.0) * 14.0) * 0.42 * in_arc * in.color_a.a;
    let arc_fill = (1.0 - smoothstep(-aa, aa, d_outer)) * in_arc * in.color_a.a;
    let arc_total = clamp(arc_fill + glow, 0.0, 1.0);
    out_rgb = out_rgb * (1.0 - arc_total) + in.color_a.rgb * arc_total;
    out_a = max(out_a, arc_total);

    // Inner thin sub-ring (e.g., cache hit rate) separated cleanly from the center label
    if (in.color_b.a > 0.01) {
        let sub_r = radius - half_t - 0.08;
        let sub_ht = half_t * 0.42;
        let d_sub = abs(r - sub_r) - sub_ht;
        let sub_track = (1.0 - smoothstep(-aa, aa, d_sub)) * 0.24 * vis;
        out_rgb = out_rgb * (1.0 - sub_track) + vec3<f32>(0.32, 0.30, 0.48) * sub_track;
        out_a = max(out_a, sub_track);

        let in_sub = step(theta, sub_progress) * step(0.002, sub_progress);
        let sub_fill = (1.0 - smoothstep(-aa, aa, d_sub)) * in_sub * in.color_b.a;
        out_rgb = out_rgb * (1.0 - sub_fill) + in.color_b.rgb * sub_fill;
        out_a = max(out_a, sub_fill);
    }

    return vec4<f32>(out_rgb, clamp(out_a, 0.0, 1.0));
}
