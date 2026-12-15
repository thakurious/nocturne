// grass.wgsl: GPU toroidal 4-card multi-blade fine grass tuft-card pass. OWNER: wave 5 W5-9f.
//
// Follows the Blueprint Bin guide `grass-rendering--brunosimon-folio-2025`: a fixed population of tussock
// anchors is generated once in `[-radius, radius]` and wrapped around the camera XZ centre with a floor-based
// toroidal period S = 2 * radius, so anchors stay world-locked until they cross the window boundary inside the
// smooth outer fade. Each anchor instance draws 4 intersecting curved cards (3 star-crossed upright curved
// cards + 1 angled ~32 deg ground-sealing card), each a 6-vertex, 4-triangle 2-segment curved quad (`48`
// indices / `16` triangles per instance: `card_idx = vi / 6u`, `local_vi = vi % 6u`). Every card samples the
// procedural 4-layer 256x256 fine grass tuft texture array generated in `passes/grass.rs`: each card paints
// 20-26 razor-fine overlapping curved blades with stable coverage-preserved mips, so the meadow is a dense
// full carpet of fine grass blades with zero corn-leaf ribbons and zero naked dirt. A continuous world-space
// position warp breaks any grid rows, card roots embed 5 cm below the ground, and the vertex shader
// frustum-culls and applies distance-adaptive card count/width LOD before doing any noise/texture work.
// Lighting uses the same globals and shadow map as forward.wgsl (groups 0 and 1); the sky/fog composite
// applies aerial perspective over the depth written.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "shadow_sampling.wgsl"

struct GrassUniforms {
    center_radius: vec4f, // xy = window centre XZ, z = radius_m, w = toroidal side S = 2 * radius_m
    map: vec4f,           // xy = patch origin_xz, z = span_m, w = 1 / span_m
    params: vec4f,        // x = cell size, y = 1 / toroidal side, zw = camera forward XZ
};

@group(3) @binding(0) var<uniform> U: GrassUniforms;
@group(3) @binding(1) var height_density: texture_2d<f32>; // Rgba16Float: ground_y, density, height_m, width_m
@group(3) @binding(2) var color_wind: texture_2d<f32>;     // Rgba8Unorm linear: base_rgb, wind_bend
@group(3) @binding(3) var tip_color: texture_2d<f32>;      // Rgba8Unorm linear: tip_rgb
@group(3) @binding(4) var tuft_tex: texture_2d_array<f32>; // Rgba8Unorm: 4 layers of procedural fine tuft sprites
@group(3) @binding(5) var tuft_samp: sampler;              // linear + mipmap linear + clamp sampler
@group(3) @binding(6) var patch_samp: sampler;             // linear clamp sampler for base / tip colour

fn sample_hd(uv: vec2f) -> vec4f {
    return textureSampleLevel(height_density, patch_samp, uv, 0.0);
}
fn sample_cw(uv: vec2f) -> vec4f {
    return textureSampleLevel(color_wind, patch_samp, uv, 0.0);
}
fn sample_tip(uv: vec2f) -> vec4f {
    return textureSampleLevel(tip_color, patch_samp, uv, 0.0);
}

fn grass_hash(p: vec2f) -> f32 {
    // Sin-free Dave Hoskins hash: MUCH cheaper than trig on the vertex shader (thousands of cards/frame).
    var q = fract(vec3f(p.x, p.y, p.x) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}
fn grass_value_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = grass_hash(i);
    let b = grass_hash(i + vec2f(1.0, 0.0));
    let c = grass_hash(i + vec2f(0.0, 1.0));
    let d = grass_hash(i + vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
// Deterministic per-(tussock, card) random stream.
fn blade_rand(seed: vec2f, salt: f32) -> f32 {
    return grass_hash(seed + vec2f(salt * 12.9898, salt * 78.233));
}

// Dual-wave rolling wind gust displacement as a fraction of card height. `bend` is the per-texel wind_bend
// value (0..1); zero wind speed stops all sway completely. `clump` is precomputed once per vertex.
fn grass_wind(xz: vec2f, bend: f32, t: f32, clump: f32) -> vec2f {
    let w = G.wind.xy;
    let speed = length(w);
    if (speed <= 1e-3) {
        return vec2f(0.0, 0.0);
    }
    let dir = w / speed;
    let side = vec2f(-dir.y, dir.x);
    let phase = t * (1.25 + 0.22 * min(speed, 12.0)) + dot(xz, vec2f(0.21, 0.17));
    let wave_a = sin(phase) + 0.45 * sin(phase * 2.17 + dot(xz, vec2f(-0.09, 0.16)) + 0.9);
    let wave_b = sin(phase * 0.63 - dot(xz, vec2f(0.13, 0.05)) + 2.1);
    let gust = 0.62 * wave_a + 0.38 * wave_b;
    let amp = (0.10 + 0.11 * min(speed, 10.0)) * bend * clump;
    return (dir * gust + side * wave_b * 0.18) * amp;
}

// Cheap sin-free cloud shadow approximation (same projection and contrast as cloud_shadow, 3 value-noise
// octaves using the arithmetic grass hash) evaluated once per vertex.
fn grass_cloud_shadow(world_pos: vec3f) -> f32 {
    let coverage = clamp(G.sky_zenith.w, 0.0, 1.0);
    if (coverage <= 0.001) { return 1.0; }
    let light_dir = G.sun_dir.xyz;
    if (abs(light_dir.y) < 0.03) { return 1.0; }
    let t = (3350.0 - world_pos.y) / light_dir.y;
    if (t <= 0.0) { return 1.0; }
    let q = world_pos.xz + light_dir.xz * t;
    let p = (q + G.wind.xy * G.time.x * 40.0) * 0.00018;
    let base = grass_value_noise(p);
    let dens = clamp((base - (1.0 - coverage)) / max(coverage, 0.05), 0.0, 1.0);
    return mix(1.0, 0.18, clamp(dens * 1.3, 0.0, 1.0));
}

struct VsIn {
    @builtin(vertex_index) vi: u32,
    @location(0) anchor: vec4f, // ax, az, rand_h, rand_yaw
};
struct VsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) world: vec3f,
    @location(1) base_rgb: vec3f,
    @location(2) tip_rgb: vec3f,
    @location(3) normal: vec3f,
    @location(4) side: vec2f,
    @location(5) side_sign: f32,
    @location(6) uv: vec2f,
    @location(7) velocity: vec2f,
    @location(8) cloud_vis: f32,
    @location(9) @interpolate(flat) layer: u32,
    @location(10) drift: f32,
};

fn collapsed_vertex() -> VsOut {
    var o: VsOut;
    // Outside the clip volume (reverse-Z clip z must be in [0, w]); no fragments are produced.
    o.pos = vec4f(0.0, 0.0, 2.0, 1.0);
    o.world = vec3f(0.0);
    o.base_rgb = vec3f(0.0);
    o.tip_rgb = vec3f(0.0);
    o.normal = vec3f(0.0, 1.0, 0.0);
    o.side = vec2f(0.0);
    o.side_sign = 0.0;
    o.uv = vec2f(0.0);
    o.velocity = vec2f(0.0);
    o.cloud_vis = 1.0;
    o.layer = 1u;
    o.drift = 0.5;
    return o;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // 4 intersecting cards per tussock, 6 vertices per 2-segment curved card:
    // local roles 0=bot-L, 1=bot-R, 2=mid-L, 3=mid-R, 4=top-L, 5=top-R.
    let card_idx = in.vi / 6u;
    let local_vi = in.vi % 6u;
    let is_top_row = local_vi >= 4u;
    let is_mid_row = local_vi >= 2u && local_vi < 4u;
    let h_frac = select(select(0.0, 0.5, is_mid_row), 1.0, is_top_row);
    let side_sign = select(1.0, -1.0, (local_vi % 2u) == 0u);

    let anchor = in.anchor.xy;
    let center = U.center_radius.xy;
    let radius = U.center_radius.z;
    let s = U.center_radius.w;
    // Floor-based toroidal wrap: never signed %, which fails across negative coordinates.
    let rel = anchor - center + vec2f(0.5 * s);
    let wrapped0 = center + (rel - floor(rel * U.params.y) * s) - vec2f(0.5 * s);

    // Fast frustum cull: anything well behind the camera collapses immediately.
    if (dot(wrapped0 - G.camera_pos.xz, U.params.zw) < -2.5) {
        return collapsed_vertex();
    }

    // Radius-relative distance-adaptive card count + widening LOD (decided before any noise / texture work).
    let d_near = 0.34 * radius;
    let d_far = 0.62 * radius;
    let cam_delta = G.camera_pos.xz - wrapped0;
    let cam_d2 = dot(cam_delta, cam_delta);
    var card_limit = 4u;
    var width_lod = 1.0;
    if (cam_d2 > d_far * d_far) {
        card_limit = 2u;
        width_lod = 1.32;
    } else if (cam_d2 > d_near * d_near) {
        card_limit = 3u;
        width_lod = 1.15;
    }
    if (card_idx >= card_limit) {
        return collapsed_vertex();
    }

    // Continuous world-space position warp (±0.75 cell) from two octaves of value noise so tussocks never
    // line up in grid rows or equal spacing — they bunch organically into overlapping mats.
    let cell = U.params.x;
    let w_macro_x = grass_value_noise(wrapped0 * 0.38) - 0.5;
    let w_macro_z = grass_value_noise(wrapped0.yx * 0.38 + vec2f(19.7, 7.3)) - 0.5;
    let w_detail = grass_value_noise(wrapped0 * 0.91 + vec2f(3.1, 41.9)) - 0.5;
    let warp = vec2f(w_macro_x * 1.3 + w_detail * 0.7, w_macro_z * 1.3 - w_detail * 0.7);
    let wrapped = wrapped0 + warp * (0.75 * cell);

    let uv_map = (wrapped - U.map.xy) * U.map.w;
    if (any(uv_map < vec2f(0.01)) || any(uv_map > vec2f(0.99))) {
        return collapsed_vertex();
    }
    let hd = sample_hd(uv_map);
    let density = clamp(hd.y, 0.0, 1.0);
    if (density < 0.04) {
        return collapsed_vertex();
    }
    let ground_y = hd.x;

    // Outside horizontal clip bounds (with margin) collapse the whole tussock.
    let clip_center = G.view_proj * vec4f(wrapped.x, ground_y, wrapped.y, 1.0);
    if (abs(clip_center.x) > clip_center.w * 1.25 || clip_center.w <= 0.0) {
        return collapsed_vertex();
    }

    // World-space multi-scale height & lushness waves.
    let wave_macro = grass_value_noise(wrapped * 0.05);
    let wave_mid = grass_value_noise(wrapped * 0.18);
    let wave_micro = grass_value_noise(wrapped * 0.55);

    // Dense meadows / forest beds (density >= 0.65) never punch bare holes: every tussock stays and the
    // wave below modulates height dramatically. Only naturally sparse biomes (desert sand, coastal dunes,
    // high alpine rock) thin out into scattered full-size tufts via a deterministic keep test.
    let thin = smoothstep(0.05, 0.55, density * (0.4 + 1.1 * wave_mid));
    let sparse = 1.0 - smoothstep(0.45, 0.70, density);
    if (sparse > 0.01) {
        let keep_prob = mix(1.0, thin, sparse);
        let keep_rnd = grass_hash(wrapped * 1.37 + vec2f(5.3, 9.1));
        if (keep_rnd >= keep_prob) {
            return collapsed_vertex();
        }
    }
    let edge_dist = length(wrapped - center);
    // World-locked organic noise warp of the horizon radius: breaks the circular cutoff seam so the
    // meadow dissolves irregularly into the terrain with zero crawling/shimmering.
    let edge_noise = (wave_macro - 0.5) * (0.28 * radius) + (wave_mid - 0.5) * (0.10 * radius);
    let dist_fade = 1.0 - smoothstep(0.45 * radius, 0.96 * radius, edge_dist + edge_noise);
    if (dist_fade <= 0.001) {
        return collapsed_vertex();
    }
    let h_wave = clamp(wave_macro * 0.55 + wave_mid * 0.35 + wave_micro * 0.10, 0.0, 1.0);
    let height_mul = mix(0.55, 1.32, smoothstep(0.18, 0.82, h_wave));

    // Deterministic per-(wrapped, card_idx) randoms for star-crossed card layout.
    let cs = wrapped * 3.7 + vec2f(f32(card_idx) * 23.17, f32(card_idx) * 11.31);
    let r1 = blade_rand(cs, 1.0);
    let r2 = blade_rand(cs, 2.0);
    let r3 = blade_rand(cs, 3.0);
    let r4 = blade_rand(cs, 4.0);
    let r5 = blade_rand(cs, 5.0);

    // Full overlapping carpet: `card_w ≈ 0.38..0.70 m` (overlapping neighboring 0.43 m tussocks by ~50%)
    // while every painted blade inside the card is only ~6 mm wide.
    let is_ground_card = card_idx == 3u;
    let footprint = select(1.0, 1.18, is_ground_card);
    // Organic card size variation (0.72..1.35x) so no two crossed cards read as identical planes.
    let card_w = clamp(hd.w * 28.0, 0.32, 0.72) * (0.72 + 0.63 * r4) * width_lod * footprint;
    let card_h = max(hd.z, 0.0) * height_mul * (0.72 + 0.63 * r3) * dist_fade;
    if (card_h <= 1e-4 || card_w <= 1e-4) {
        return collapsed_vertex();
    }

    let cw = sample_cw(uv_map);
    let tip = sample_tip(uv_map);
    let wind_bend = clamp(cw.a, 0.0, 1.0);
    let t_now = G.time.x;
    let t_prev = G.time.x - G.time.y;

    // Card yaw: 3 star-crossed cards at yaw + 0 / 60 / 120 deg + jitter, plus 1 angled ground-sealing card.
    var yaw = in.anchor.w * 6.28318530718 + f32(card_idx) * 1.0471975512 + (r1 - 0.5) * 0.42;
    if (is_ground_card) {
        yaw = in.anchor.w * 6.28318530718 + 0.5235987756 + (r1 - 0.5) * 1.1;
    }
    // Varied layer selection across cards; angled ground-sealing card always uses dense ground-cover layer 1.
    var layer = min(u32(r5 * 4.0), 3u);
    if (is_ground_card) {
        layer = 1u;
    }

    let dir = vec2f(cos(yaw), sin(yaw));
    let perp = vec2f(-dir.y, dir.x);
    // Staggered roots (±0.07 m along the card plane + ±0.04 m across) so the crossed cards never share
    // one rigid vertical seam.
    let card_stagger = (f32(card_idx) - 1.0) * 0.045 + (r2 - 0.5) * 0.10;
    let root_xz = wrapped + dir * card_stagger + perp * (r4 - 0.5) * 0.08;
    let card_right = vec3f(dir.x, 0.0, dir.y);
    var card_up = vec3f(0.0, 1.0, 0.0);
    if (is_ground_card) {
        let tilt = 0.6632251158; // ~38 degrees off-vertical low-lying ground carpet
        let lean = (r2 - 0.5) * 2.0 * 0.24;
        card_up = normalize(vec3f(perp.x * sin(tilt + lean), cos(tilt + lean), perp.y * sin(tilt + lean)));
    } else {
        // Subtle ±12 degree outward lean per vertical card breaks up rigid intersecting planes.
        let lean = (r2 - 0.5) * 2.0 * 0.20943951;
        card_up = normalize(vec3f(perp.x * sin(lean), cos(lean), perp.y * sin(lean)));
    }

    let wind_clump = 0.65 + 0.35 * grass_value_noise(root_xz * 0.12 + vec2f(4.1, 1.7));
    let wind_now = grass_wind(root_xz, wind_bend, t_now, wind_clump);
    let wind_prev = grass_wind(root_xz, wind_bend, t_prev, wind_clump);

    // Smooth quadratic bend along h_frac in {0.0, 0.5, 1.0}: base rooted, mid 0.35x, top 1.0x with a subtle
    // vertical droop as the tuft leans into the wind.
    let h = h_frac;
    let bend_h = 0.4 * h + 0.6 * h * h; // 0.0 -> 0.0, 0.5 -> 0.35, 1.0 -> 1.0
    let droop_now = card_h * 0.10 * bend_h * clamp(length(wind_now) * 2.2, 0.0, 0.8);
    let droop_prev = card_h * 0.10 * bend_h * clamp(length(wind_prev) * 2.2, 0.0, 0.8);
    let base = vec3f(root_xz.x, ground_y - 0.05, root_xz.y);
    let lateral = card_right * (side_sign * 0.5 * card_w);
    let center_now = base
        + card_up * (card_h * h)
        + vec3f(wind_now.x * card_h * bend_h, -droop_now, wind_now.y * card_h * bend_h);
    let center_prev = base
        + card_up * (card_h * h)
        + vec3f(wind_prev.x * card_h * bend_h, -droop_prev, wind_prev.y * card_h * bend_h);
    let world_now = center_now + lateral;
    let world_prev = center_prev + lateral;

    var n = cross(card_right, card_up);
    let nl = length(n);
    n = select(vec3f(0.0, 1.0, 0.0), n / max(nl, 1e-4), nl > 1e-4);

    // Physically grounded chlorophyll colour: modest per-card brightness/warmth micro-variation plus a
    // world-space macro drift value (interpolated to the fragment) that modulates lush emerald <-> olive-gold.
    let bright = 0.90 + 0.20 * fract(r3 * 7.13 + r4 * 5.77);
    let warm = (fract(r2 * 11.11 + r3 * 9.37) - 0.5) * 2.0;
    let warm_mul = vec3f(1.0 + 0.06 * warm, 1.0 + 0.015 * warm, 1.0 - 0.05 * warm);
    let base_lit = cw.rgb * warm_mul * bright;
    let tip_lit = tip.rgb * warm_mul * bright;
    let drift = smoothstep(0.32, 0.78, grass_value_noise(wrapped * 0.042 + vec2f(17.3, -9.1)));

    var o: VsOut;
    o.pos = G.view_proj * vec4f(world_now, 1.0);
    o.world = world_now;
    o.base_rgb = base_lit;
    o.tip_rgb = tip_lit;
    o.normal = n;
    o.side = dir;
    o.side_sign = side_sign;
    // Card sprite UV: u = 0 left -> 1 right, v = 1 bottom root -> 0 top tips.
    o.uv = vec2f(select(1.0, 0.0, side_sign < 0.0), 1.0 - h);
    o.layer = layer;
    o.drift = drift;
    // Cloud shadows vary over hundreds of metres: evaluate once per vertex and interpolate across the
    // card so dense overdraw never pays the cloud noise per fragment.
    o.cloud_vis = grass_cloud_shadow(world_now);
    let cur = G.view_proj_nj * vec4f(world_now, 1.0);
    let prv = G.prev_view_proj_nj * vec4f(world_prev, 1.0);
    let cur_w = select(cur.w, 1e-5, abs(cur.w) > 1e-5);
    let prv_w = select(prv.w, 1e-5, abs(prv.w) > 1e-5);
    o.velocity = (cur.xy / cur_w - prv.xy / prv_w) * vec2f(0.5, -0.5);
    return o;
}

struct FsIn {
    @builtin(position) pos: vec4f,
    @location(0) world: vec3f,
    @location(1) base_rgb: vec3f,
    @location(2) tip_rgb: vec3f,
    @location(3) normal: vec3f,
    @location(4) side: vec2f,
    @location(5) side_sign: f32,
    @location(6) uv: vec2f,
    @location(7) velocity: vec2f,
    @location(8) cloud_vis: f32,
    @location(9) @interpolate(flat) layer: u32,
    @location(10) drift: f32,
};
struct FsOut {
    @location(0) color: vec4f,
    @location(1) velocity: vec2f,
};

// Cheap single-tap key-light visibility for dense grass blades: same cascade selection, bias and
// world-layer fallback as `sun_shadow`, with per-vertex cloud attenuation so the fragment shader stays
// cheap under heavy grass overdraw.
fn grass_sun_shadow(world_pos: vec3f, world_normal: vec3f, view_depth: f32, clouds: f32) -> f32 {
    let count = u32(shadow.params.x);
    if (count == 0u) {
        return clouds;
    }
    let ndl = dot(world_normal, G.sun_dir.xyz);
    if (ndl <= -0.05) {
        return 0.0;
    }
    let margin = 3.5 * shadow.params.y;
    var vis = 1.0;
    var found = false;
    for (var i = 0u; i < count; i = i + 1u) {
        let texel = shadow.texel[i];
        let c = shadow_coords(i, shadow_bias_point(world_pos, world_normal, ndl, texel));
        let edge = layer_edge_distance(c) - margin;
        if (edge <= 0.0) {
            continue;
        }
        let ref_depth = c.z + (texel * 1.0 + 0.012) * shadow.depth_scale[i];
        vis = shadow_tap(c.xy, i, ref_depth);
        found = true;
        break;
    }
    if (!found && shadow.params.w > 0.5) {
        let c = shadow_coords(4u, shadow_bias_point(world_pos, world_normal, ndl, shadow.world.x));
        if (layer_edge_distance(c) - margin > 0.0) {
            let ref_depth = c.z + (shadow.world.x * 1.0 + 0.012) * shadow.world.y;
            vis = shadow_tap(c.xy, count, ref_depth);
        }
    }
    return vis * clouds;
}

fn grass_ambient_irradiance(n: vec3f) -> vec3f {
    let n2 = n * n;
    let ix = select(0u, 1u, n.x < 0.0);
    let iy = select(2u, 3u, n.y < 0.0);
    let iz = select(4u, 5u, n.z < 0.0);
    return n2.x * G.ambient_cube[ix].xyz + n2.y * G.ambient_cube[iy].xyz + n2.z * G.ambient_cube[iz].xyz;
}

@fragment
fn fs_main(in: FsIn) -> FsOut {
    // Derivatives FIRST in uniform control flow (before any discard / branch).
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);
    let tex = textureSampleGrad(tuft_tex, tuft_samp, in.uv, i32(in.layer), duvdx, duvdy);
    // Mip-scaled coverage-preserving alpha test (matches forward.wgsl cut-out behavior).
    let sz = f32(textureDimensions(tuft_tex).x);
    let mip = max(log2(max(max(length(duvdx), length(duvdy)) * sz, 1e-8)), 0.0);
    if (tex.a * (1.0 + mip * 0.25) < 0.42) {
        discard;
    }

    let view_vec = G.camera_pos.xyz - in.world;
    let dist = length(view_vec);
    let v = view_vec / max(dist, 1e-4);

    // Per-pixel blade height from the tuft sprite: 0 at root -> 1 at tip.
    let t = clamp(tex.g, 0.0, 1.0);
    // Strong internal blade contrast: deep shadowed clump interior (0.28x) vs crisp lit outer arching blades.
    let blade_shade = 0.28 + 0.82 * tex.r;
    var albedo = mix(in.base_rgb, in.tip_rgb, pow(t, 0.85)) * blade_shade;
    // Macro meadow colour drift: lush deep emerald <-> warm sunlit olive-gold (kept green/olive, never pale).
    let emerald = vec3f(0.88, 1.05, 0.92);
    let olive_gold = vec3f(1.18, 1.04, 0.78);
    albedo *= mix(emerald, olive_gold, clamp(in.drift, 0.0, 1.0));
    // Subtle golden seed-head / dried-blade accent on the B channel.
    albedo = mix(albedo, in.tip_rgb * vec3f(1.30, 1.15, 0.65), tex.b * 0.45);

    // Gently pull distant cards toward the ground-matched base tone so the outer meadow
    // dissolves seamlessly into the terrain.
    let radius = U.center_radius.z;
    let edge_dist = length(in.world.xz - U.center_radius.xy);
    let far_blend = smoothstep(0.48 * radius, 0.95 * radius, edge_dist);
    albedo = mix(albedo, in.base_rgb * 1.18, far_blend);

    // Soft terrain-blended normal (75% +Y, 25% card tilt) + rounded tuft cross-shading.
    let side3 = vec3f(in.side.x, 0.0, in.side.y);
    var n = normalize(in.normal);
    if (dot(n, v) < 0.0) {
        n = -n;
    }
    n = normalize(n + side3 * (in.side_sign * 0.12));
    n = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.75));

    // Grounded root AO (deep dark crevices at the clump base -> sunlit fine tips).
    let ao = mix(0.24, 1.0, pow(t, 0.72));

    let sun_l = normalize(G.sun_dir.xyz);
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let sun_vis = grass_sun_shadow(in.world, n, view_depth, in.cloud_vis);
    let ndl = max(dot(n, sun_l), 0.0);
    let direct = albedo * (G.sun_illum.xyz / PI) * (ndl * sun_vis * ao);
    // Gentle sunlit specular sheen on the upper blades.
    let h_vec = normalize(sun_l + v);
    let spec = pow(max(dot(n, h_vec), 0.0), 24.0) * 0.18 * t * sun_vis;
    let sheen = G.sun_illum.xyz * spec * vec3f(1.0, 0.98, 0.84);

    // Soft warm translucent backlight when the sun shines through the blades from behind.
    let backlight = pow(clamp(dot(v, -sun_l), 0.0, 1.0), 2.5) * 0.48 * t * max(sun_vis, 0.15);
    let back = albedo * G.sun_illum.xyz * backlight * mix(vec3f(1.0), vec3f(1.0, 0.88, 0.62), 0.5);

    let n_amb = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35));
    let irradiance = grass_ambient_irradiance(n_amb);
    let ambient = albedo * (irradiance / PI) * ao;

    let color = max(direct + sheen + back + ambient, vec3f(0.0)) * G.exposure.x;
    var o: FsOut;
    o.color = vec4f(color, 1.0);
    o.velocity = in.velocity;
    return o;
}
