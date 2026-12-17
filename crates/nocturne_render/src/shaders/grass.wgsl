// grass.wgsl: GPU dual-ring toroidal smooth flowing Bézier-blade grass pass. OWNER: wave 5 W5-9i.
//
// Two nested frustum-biased toroidal anchor populations are generated once: Ring 0 (near) is a compact
// high-density plush carpet, Ring 1 (mid/far) is a wider rolling carpet with an inner hole around Ring 0.
// Each anchor wraps around its ring centre with a floor-based toroidal period S = 2 * radius, so anchors stay
// world-locked until they cross the window boundary inside the smooth fade. Each anchor instance expands in
// the vertex shader to up to 6 smooth 7-vertex quadratic Bézier blades (`blade_idx = vi / 7u`,
// `local_vi = vi % 7u`, 90 indices / 30 triangles per anchor; Ring 1 draws only 4 blades / 60 indices):
// root/mid/upper station pairs plus a single tapered tip vertex, with zero alpha cutout, zero discard and
// zero tuft texture array. Ring 0 blends a short lush under-carpet tier with tall flowing crest blades; all
// blades arch gracefully along a coherent world-space wind flow field (swirl + rolling gust waves), blend
// their soft normals toward +Y, and write exact TAA motion vectors into the velocity target.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "surface.wgsl"
#include "pbr.wgsl"
#include "shadow_sampling.wgsl"
#include "ambient.wgsl"
#include "local_lights.wgsl"

// Shared toroidal ground-track map (R=depth, G=rim), on the grass pass's private group 3 for blade crushing.
@group(3) @binding(4) var grass_tracks: texture_2d<f32>;

struct GrassUniforms {
    center_radius: vec4f, // xy = ring toroidal centre XZ, z = ring radius_m, w = toroidal side S = 2 * radius_m
    map: vec4f,           // xy = patch origin_xz, z = span_m, w = 1 / span_m
    params: vec4f,        // x = cell size, y = 1 / toroidal side, zw = camera forward XZ
    ring: vec4f,          // Ring 0: [c0x, c0y, 0, 1]; Ring 1: [c0x, c0y, near_radius, width_scale]
};

@group(3) @binding(0) var<uniform> U: GrassUniforms;
@group(3) @binding(1) var height_density: texture_2d<f32>; // Rgba16Float: ground_y, density, height_m, width_m
@group(3) @binding(2) var color_wind: texture_2d<f32>;     // Rgba8Unorm linear: base_rgb, wind_bend
@group(3) @binding(3) var tip_color: texture_2d<f32>;      // Rgba8Unorm linear: tip_rgb

// Manual bilinear `textureLoad` (no sampler binding needed; keeps group 3 at bindings 0..3, and group 1's
// `lin_samp` is fragment-only so the vertex shader cannot use it).
fn sample_bilinear(tex: texture_2d<f32>, uv: vec2f) -> vec4f {
    let dims_i = vec2i(textureDimensions(tex));
    let p = uv * vec2f(dims_i) - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = fract(p);
    let hi = dims_i - vec2i(1);
    let i0 = clamp(i, vec2i(0), hi);
    let i1 = clamp(i + vec2i(1), vec2i(0), hi);
    let a = textureLoad(tex, i0, 0);
    let b = textureLoad(tex, vec2i(i1.x, i0.y), 0);
    let c = textureLoad(tex, vec2i(i0.x, i1.y), 0);
    let d = textureLoad(tex, i1, 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
fn sample_hd(uv: vec2f) -> vec4f {
    return sample_bilinear(height_density, uv);
}
fn sample_cw(uv: vec2f) -> vec4f {
    return sample_bilinear(color_wind, uv);
}
fn sample_tip(uv: vec2f) -> vec4f {
    return sample_bilinear(tip_color, uv);
}
// Manual bilinear fetch of the R/G track map (vertex-stage safe: no sampler needed).
fn sample_track_bilinear(uv: vec2f) -> vec2f {
    let dims_i = vec2i(textureDimensions(grass_tracks));
    let p = uv * vec2f(dims_i) - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = fract(p);
    let hi = dims_i - vec2i(1);
    let i0 = clamp(i, vec2i(0), hi);
    let i1 = clamp(i + vec2i(1), vec2i(0), hi);
    let a = textureLoad(grass_tracks, i0, 0).rg;
    let b = textureLoad(grass_tracks, vec2i(i1.x, i0.y), 0).rg;
    let c = textureLoad(grass_tracks, vec2i(i0.x, i1.y), 0).rg;
    let d = textureLoad(grass_tracks, i1, 0).rg;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn grass_hash(p: vec2f) -> f32 {
    // Sin-free Dave Hoskins hash: MUCH cheaper than trig on the vertex shader.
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
// Deterministic per-(anchor, blade) random stream.
fn blade_rand(seed: vec2f, salt: f32) -> f32 {
    return grass_hash(seed + vec2f(salt * 12.9898, salt * 78.233));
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
    @location(4) velocity: vec2f,
    @location(5) cloud_vis: f32,
    @location(6) gust: f32,
    @location(7) t: f32,
    @location(8) drift: f32,
    @location(9) horizon_fade: f32,
    @location(10) crush: f32,
};

fn collapsed_vertex() -> VsOut {
    var o: VsOut;
    // Outside the clip volume (reverse-Z clip z must be in [0, w]); no fragments are produced.
    o.pos = vec4f(0.0, 0.0, 2.0, 1.0);
    o.world = vec3f(0.0);
    o.base_rgb = vec3f(0.0);
    o.tip_rgb = vec3f(0.0);
    o.normal = vec3f(0.0, 1.0, 0.0);
    o.velocity = vec2f(0.0);
    o.cloud_vis = 1.0;
    o.gust = 0.35;
    o.t = 0.0;
    o.drift = 0.5;
    o.horizon_fade = 0.0;
    o.crush = 0.0;
    return o;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // Up to 6 blades per anchor, 7 vertices per quadratic Bézier ribbon:
    // local 0/1 = root L/R (t = 0.0), 2/3 = lower mid L/R (t = 0.33),
    // 4/5 = upper mid L/R (t = 0.67), 6 = tapered tip (t = 1.0).
    let blade_idx = in.vi / 7u;
    let local_vi = in.vi % 7u;
    let side_sign = select(select(1.0, -1.0, (local_vi % 2u) == 0u), 0.0, local_vi == 6u);
    var h_frac = 0.0;
    if (local_vi >= 2u && local_vi < 4u) { h_frac = 0.33; }
    if (local_vi >= 4u && local_vi < 6u) { h_frac = 0.67; }
    if (local_vi == 6u) { h_frac = 1.0; }

    let anchor = in.anchor.xy;
    let is_far_ring = U.ring.z > 0.5;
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

    // Ring 1 inner hole early-out BEFORE any heavy texture / noise work.
    if (is_far_ring && length(wrapped0 - U.ring.xy) < 0.36 * U.ring.z) {
        return collapsed_vertex();
    }

    // Continuous world-space position warp (±0.65 cell) breaks any grid rows.
    let cell = U.params.x;
    let w_macro_x = grass_value_noise(wrapped0 * 0.38) - 0.5;
    let w_macro_z = grass_value_noise(wrapped0.yx * 0.38 + vec2f(19.7, 7.3)) - 0.5;
    let w_detail = grass_value_noise(wrapped0 * 0.91 + vec2f(3.1, 41.9)) - 0.5;
    let warp = vec2f(w_macro_x * 1.3 + w_detail * 0.7, w_macro_z * 1.3 - w_detail * 0.7);
    let wrapped = wrapped0 + warp * (0.65 * cell);

    // Ground deformation tracks crush blades down into the carved ruts so terrain ruts stay readable in grass.
    var track_crush = 0.0;
    if (G.track_params.w > 0.5 && G.track_params.z > 0.001) {
        let tuv = (wrapped - G.weather2.zw) * G.track_params.y + vec2f(0.5);
        if (all(tuv >= vec2f(0.0)) && all(tuv <= vec2f(1.0))) {
            let tedge = min(min(tuv.x, 1.0 - tuv.x), min(tuv.y, 1.0 - tuv.y));
            let tr = sample_track_bilinear(tuv);
            track_crush = clamp((tr.x * 15.0 + tr.y * 9.0) * smoothstep(0.0, 0.04, tedge) * G.track_params.z, 0.0, 1.0);
        }
    }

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

    // Outside horizontal clip bounds (with margin) collapse the whole anchor.
    let clip_center = G.view_proj * vec4f(wrapped.x, ground_y, wrapped.y, 1.0);
    if (abs(clip_center.x) > clip_center.w * 1.25 || clip_center.w <= 0.0) {
        return collapsed_vertex();
    }

    // World-space multi-scale height & lushness waves.
    let wave_macro = grass_value_noise(wrapped * 0.05);
    let wave_mid = grass_value_noise(wrapped * 0.18);
    let wave_micro = grass_value_noise(wrapped * 0.55);

    // Dense meadows / forest beds (density >= 0.65) never punch bare holes: every anchor stays and the
    // wave below modulates height dramatically. Only naturally sparse biomes thin out into scattered blades.
    let thin = smoothstep(0.05, 0.55, density * (0.4 + 1.1 * wave_mid));
    let sparse = 1.0 - smoothstep(0.45, 0.70, density);
    if (sparse > 0.01) {
        let keep_prob = mix(1.0, thin, sparse);
        let keep_rnd = grass_hash(wrapped * 1.37 + vec2f(5.3, 9.1));
        if (keep_rnd >= keep_prob) {
            return collapsed_vertex();
        }
    }

    // Ring handoff: wide wavy stochastic band. Ring 0 never shrinks height; it thins blades stochastically
    // while gently widening survivors, and Ring 1 admits blades across the same band at 100% full height.
    let near_r = select(radius, U.ring.z, is_far_ring);
    let near_center = select(U.center_radius.xy, U.ring.xy, is_far_ring);
    let d0 = length(wrapped - near_center);
    let edge_noise_near = (wave_macro - 0.5) * (0.24 * near_r) + (wave_mid - 0.5) * (0.10 * near_r);
    let t_band = smoothstep(0.48 * near_r, 0.98 * near_r, d0 + edge_noise_near);
    let cs = wrapped * 3.7 + vec2f(f32(blade_idx) * 23.17, f32(blade_idx) * 11.31);
    let h_rnd = blade_rand(cs, 14.0);
    var dist_fade = 1.0;
    var horizon_fade = 0.0;
    var handoff_w = 1.0;
    if (!is_far_ring) {
        if (d0 + edge_noise_near >= 0.98 * near_r || h_rnd < t_band) {
            return collapsed_vertex();
        }
        handoff_w = 1.0 + 0.45 * t_band;
    } else {
        if (t_band <= 0.001 || h_rnd >= t_band) {
            return collapsed_vertex();
        }
        let edge_dist = length(wrapped - U.center_radius.xy);
        let edge_noise_far = (wave_macro - 0.5) * (0.30 * radius) + (wave_mid - 0.5) * (0.12 * radius);
        let outer_fade = 1.0 - smoothstep(0.50 * radius, 0.98 * radius, edge_dist + edge_noise_far);
        horizon_fade = smoothstep(0.35 * radius, 0.95 * radius, edge_dist + edge_noise_far);
        dist_fade = outer_fade;
    }
    if (dist_fade <= 0.001) {
        return collapsed_vertex();
    }

    // Ring 0 renders all 6 blades across its compact ~15 m radius. Ring 1 already draws 4 blades and may thin
    // to 2 blades with a slight widening beyond 0.62 * radius to keep distant GPU cost tiny.
    var width_lod = 1.0;
    if (is_far_ring && length(wrapped - U.center_radius.xy) > 0.62 * radius) {
        if (blade_idx >= 2u) {
            return collapsed_vertex();
        }
        width_lod = 1.45;
    }

    let h_wave = clamp(wave_macro * 0.55 + wave_mid * 0.35 + wave_micro * 0.10, 0.0, 1.0);
    let height_mul = mix(0.68, 1.32, h_wave);

    // Deterministic per-(wrapped, blade_idx) randoms.
    let r1 = blade_rand(cs, 1.0);
    let r2 = blade_rand(cs, 2.0);
    let r3 = blade_rand(cs, 3.0);
    let r4 = blade_rand(cs, 4.0);
    let rnd_place = blade_rand(cs, 6.0);
    let rnd_r = blade_rand(cs, 7.0);
    let rnd_h = blade_rand(cs, 8.0);
    let rnd_arch = blade_rand(cs, 9.0);
    let rnd_w = blade_rand(cs, 10.0);
    let rnd_angle = blade_rand(cs, 11.0);

    // Uniform-random blade spread across the whole cell (sqrt radius for uniform disc density) so the blades
    // weave into one continuous meadow instead of pinching into isolated V-bunches.
    let place_angle = rnd_place * 6.28318530718;
    let place_r = sqrt(rnd_r) * 0.62 * cell;
    let blade_xz = wrapped + vec2f(cos(place_angle), sin(place_angle)) * place_r;

    // Two-tier meadow carpet shared identically by both rings: the first 3 blades of Ring 0 (2 of Ring 1)
    // form a short lush under-layer, while the remaining flowing crest blades arch taller above it.
    let is_under = (!is_far_ring && blade_idx < 3u) || (is_far_ring && blade_idx < 2u);
    var tier_h = 0.88 + 0.44 * rnd_h;
    var tier_w = 1.0;
    var lean_mul = 0.58 + 0.38 * rnd_arch;
    var tip_y_scale = 0.74;
    if (is_under) {
        tier_h = 0.62 + 0.22 * rnd_h;
        tier_w = 1.20;
        lean_mul = 0.72 + 0.32 * rnd_arch;
        tip_y_scale = 0.62;
    }

    // Graceful arched blade length (an arched blade's vertical height is ~0.6x H).
    let H_base = max(hd.z, 0.0) * height_mul * tier_h * dist_fade;
    let H = H_base * (1.0 - 0.62 * track_crush);
    if (H <= 1e-4) {
        return collapsed_vertex();
    }

    let cw = sample_cw(uv_map);
    let tip = sample_tip(uv_map);
    let wind_bend = clamp(cw.a, 0.0, 1.0);

    // Coherent world-space wind flow: prevailing direction + broad curling swirl across the hills.
    let wind = G.wind.xy;
    let speed = length(wind);
    let base_raw = select(vec2f(0.85, 0.52), wind / max(speed, 1e-3), speed > 1e-3);
    let base_dir = normalize(base_raw);
    let swirl_angle = (grass_value_noise(blade_xz * 0.032) - 0.5) * 1.10 + (rnd_angle - 0.5) * 0.45;
    let swirl_c = cos(swirl_angle);
    let swirl_s = sin(swirl_angle);
    let flow_dir = vec2f(
        base_dir.x * swirl_c - base_dir.y * swirl_s,
        base_dir.x * swirl_s + base_dir.y * swirl_c
    );

    // Rolling gust wave sweeping across the meadow. In still air the motion stops (frozen at 0.35) while the
    // gentle natural prevailing-breeze lay remains. Storm gust strength speeds the sweep and deepens the bend.
    let gust_strength = clamp(G.foliage_season_tint.w, 0.0, 1.0);
    let gust_freq = 1.35 + 0.26 * min(speed, 10.0) + 0.36 * gust_strength;
    let wave_base = dot(blade_xz, base_dir) * 0.24 + grass_value_noise(blade_xz * 0.075) * 4.2;
    let wave_phase_now = wave_base - G.time.x * gust_freq;
    let wave_phase_prev = wave_base - (G.time.x - G.time.y) * gust_freq;
    let gust_now = select(0.35, 0.5 + 0.5 * sin(wave_phase_now), speed > 1e-3);
    let gust_prev = select(0.35, 0.5 + 0.5 * sin(wave_phase_prev), speed > 1e-3);
    let bend_amp = 0.38 + 0.62 * gust_strength;
    let dip_amp = 0.18 + 0.20 * gust_strength;

    // Carved ground tracks physically flatten blades: vertical arch collapses while the blade lays out along its
    // flow direction inside wheel ruts and footprints.
    let flat_y = 1.0 - 0.86 * track_crush;
    let flat_lean = 1.0 + 1.55 * track_crush;

    // Sweeping horizontal lean + graceful arched tip height (exact now/prev for TAA motion vectors).
    let lean_now = H * (lean_mul + bend_amp * gust_now * wind_bend) * flat_lean;
    let lean_prev = H * (lean_mul + bend_amp * gust_prev * wind_bend) * flat_lean;
    let tip_y_now = H * clamp(tip_y_scale - dip_amp * gust_now * wind_bend, 0.26, 0.78) * flat_y;
    let tip_y_prev = H * clamp(tip_y_scale - dip_amp * gust_prev * wind_bend, 0.26, 0.78) * flat_y;

    let P0 = vec3f(blade_xz.x, ground_y - 0.035, blade_xz.y);
    let P1_now = P0 + vec3f(flow_dir.x * lean_now * 0.30, H * 0.56 * flat_y, flow_dir.y * lean_now * 0.30);
    let P2_now = P0 + vec3f(flow_dir.x * lean_now, tip_y_now, flow_dir.y * lean_now);
    let P1_prev = P0 + vec3f(flow_dir.x * lean_prev * 0.30, H * 0.56 * flat_y, flow_dir.y * lean_prev * 0.30);
    let P2_prev = P0 + vec3f(flow_dir.x * lean_prev, tip_y_prev, flow_dir.y * lean_prev);

    // Quadratic Bézier evaluation at station t = h_frac.
    let omt = 1.0 - h_frac;
    let b0 = omt * omt;
    let b1 = 2.0 * omt * h_frac;
    let b2 = h_frac * h_frac;
    let center_now = P0 * b0 + P1_now * b1 + P2_now * b2;
    let center_prev = P0 * b0 + P1_prev * b1 + P2_prev * b2;
    let tang_now = normalize(2.0 * omt * (P1_now - P0) + 2.0 * h_frac * (P2_now - P1_now));

    // Plush ribbon width: ~4.0-5.2 cm base in Grassland Ring 0 (width-compensated on Ring 1), tapering along
    // pow(1-t, 0.78) to a soft tip, with a view-distance anti-aliasing floor that eliminates 1-px stair-steps.
    let base_w = max(hd.w, 0.0) * (2.35 + 0.70 * rnd_w) * tier_w * U.ring.w * width_lod * handoff_w * sqrt(max(dist_fade, 0.0));
    let cam_dist = length(G.camera_pos.xyz - center_now);
    let min_half_w = cam_dist * 0.0015 * (1.0 - 0.55 * h_frac) * smoothstep(0.0, 0.25, dist_fade);
    let half_w = max(0.5 * base_w * pow(max(1.0 - h_frac, 0.0), 0.78), min_half_w);

    // Ribbon width perpendicular to flow_dir, gently twisted 55% toward the camera-facing side with
    // sign-aligned orientation (so edge-on ribbons widen without shrinking/twisting).
    let flow_side = vec2f(-flow_dir.y, flow_dir.x);
    let to_cam_v = G.camera_pos.xz - blade_xz;
    let to_cam = to_cam_v / max(length(to_cam_v), 1e-4);
    let face_side_raw = vec2f(-to_cam.y, to_cam.x);
    let face_side = select(-face_side_raw, face_side_raw, dot(flow_side, face_side_raw) >= 0.0);
    let side_dir = normalize(mix(flow_side, face_side, 0.55));
    let side3 = vec3f(side_dir.x, 0.0, side_dir.y);
    let lateral = side3 * (side_sign * half_w);
    let world_now = center_now + lateral;
    let world_prev = center_prev + lateral;

    var n = cross(tang_now, side3);
    let nl = length(n);
    n = select(vec3f(0.0, 1.0, 0.0), n / max(nl, 1e-4), nl > 1e-4);

    // Cohesive sunlit meadow colour with gentle ±8% per-blade variation.
    let bright = 0.92 + 0.16 * fract(r1 * 7.13 + r3 * 5.77);
    let warm = (fract(r2 * 11.11 + r4 * 9.37) - 0.5) * 2.0;
    let warm_mul = vec3f(1.0 + 0.04 * warm, 1.0 + 0.012 * warm, 1.0 - 0.035 * warm);
    let base_lit = cw.rgb * warm_mul * bright;
    let tip_lit = tip.rgb * warm_mul * bright;
    let drift = smoothstep(0.32, 0.78, grass_value_noise(wrapped * 0.042 + vec2f(17.3, -9.1)));

    var o: VsOut;
    o.pos = G.view_proj * vec4f(world_now, 1.0);
    o.world = world_now;
    o.base_rgb = base_lit;
    o.tip_rgb = tip_lit;
    o.normal = n;
    o.gust = gust_now;
    o.t = h_frac;
    o.drift = drift;
    o.horizon_fade = horizon_fade;
    o.crush = track_crush;
    // Cloud shadows vary over hundreds of metres: evaluate once per vertex and interpolate along the blade.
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
    @location(4) velocity: vec2f,
    @location(5) cloud_vis: f32,
    @location(6) gust: f32,
    @location(7) t: f32,
    @location(8) drift: f32,
    @location(9) horizon_fade: f32,
    @location(10) crush: f32,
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

@fragment
fn fs_main(in: FsIn) -> FsOut {
    LIGHT_FRAG = in.pos;
    LIGHT_WORLD = vec4f(in.world, 1.0);
    let view_vec = G.camera_pos.xyz - in.world;
    let dist = length(view_vec);
    let v = view_vec / max(dist, 1e-4);

    // Smooth root-to-tip gradient: seamless terrain-matched root -> sunlit chlorophyll arching tip.
    let t = clamp(in.t, 0.0, 1.0);
    let gust = clamp(in.gust, 0.0, 1.0);
    let hf = clamp(in.horizon_fade, 0.0, 1.0);
    let far_damp = 1.0 - hf;
    var albedo = mix(in.base_rgb, in.tip_rgb, smoothstep(0.0, 1.0, t));
    // Seasonal foliage tint (default [1,1,1] = neutral identity): autumn turns meadows golden-amber.
    albedo = season_foliage_tint(albedo, G.foliage_season_tint.rgb);
    // Broad velvety Ghost-of-Tsushima wave bands (rich emerald <-> sunlit olive-gold) with a subtle gust lift.
    albedo *= mix(vec3f(0.84, 0.96, 0.86), vec3f(1.14, 1.05, 0.80), clamp(in.drift, 0.0, 1.0));
    albedo *= 0.94 + 0.14 * gust * t;

    // Seamless horizon melt: blend up to 90% toward the seasonally tinted terrain-matched ground tone
    // so Ring 1's outer edge melts invisibly into the distant hillside across all seasons.
    let base_season = season_foliage_tint(in.base_rgb, G.foliage_season_tint.rgb);
    albedo = mix(albedo, base_season * 1.18, hf * 0.90);

    // Wave 6 W6-4 weather response: snow-dusted/frosted upper blades in snow cover and rain-darkened wet grass.
    let snow = clamp(G.weather2.x, 0.0, 1.0);
    let wet = clamp(G.weather.z, 0.0, 1.0);
    if (snow > 0.001) {
        let snow_col = vec3f(0.78, 0.83, 0.89) * 0.88;
        let snow_base = smoothstep(0.42, 0.95, snow) * 0.38;
        albedo = mix(albedo, snow_col, snow_base);
        let snow_tip = smoothstep(0.24, 0.85, snow) * smoothstep(0.16, 0.95, t) * 0.88;
        albedo = mix(albedo, snow_col, snow_tip);
    }
    if (wet > 0.001) {
        albedo *= mix(vec3f(1.0), vec3f(0.74, 0.79, 0.76), wet * 0.66);
    }
    // Crushed grass inside carved ground tracks reads as damp mud / flattened earth.
    let crush = clamp(in.crush, 0.0, 1.0);
    if (crush > 0.001) {
        albedo = mix(albedo, vec3f(0.15, 0.115, 0.075), crush * 0.58);
    }

    // Silky terrain-blended normal: 84% +Y, 16% smooth blade curve (zero harsh faceted strips).
    var bn = in.normal;
    let bl = length(bn);
    bn = select(vec3f(0.0, 1.0, 0.0), bn / max(bl, 1e-4), bl > 1e-4);
    if (dot(bn, v) < 0.0) {
        bn = -bn;
    }
    let n = normalize(mix(vec3f(0.0, 1.0, 0.0), bn, 0.16));

    // Soft root AO floor: grounded depth without black roots; lifted toward 1.0 across the horizon melt.
    let ao = mix(mix(0.50, 1.0, pow(t, 0.66)), 1.0, hf * 0.75);

    let sun_l = normalize(G.sun_dir.xyz);
    let sun_elev_fade = smoothstep(0.06, 0.34, sun_l.y);
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let sun_vis = grass_sun_shadow(in.world, n, view_depth, in.cloud_vis);
    // Soft wrap diffuse (lift damped toward plain Lambert at the horizon) + rolling wind-wave crest sheen.
    let wrap_ndl_full = clamp((dot(n, sun_l) + 0.28) / 1.28, 0.0, 1.0);
    let ndl_plain = clamp(dot(n, sun_l), 0.0, 1.0);
    let wrap_ndl = mix(ndl_plain, wrap_ndl_full, far_damp);
    let crest = 0.22 * gust * t * far_damp;
    let direct = albedo * (G.sun_illum.xyz / PI) * ((wrap_ndl * sun_vis + crest * (0.35 + 0.65 * sun_vis)) * ao);
    // Warm golden-green sunlit specular sheen on upper arching blades, attenuated and warmed at grazing sunrise
    // so low-sun grass glows golden-amber instead of bleaching silver-white.
    let h_vec = normalize(sun_l + v);
    let spec = pow(max(dot(n, h_vec), 0.0), 18.0) * 0.20 * t * sun_vis * (0.55 + 0.45 * gust) * far_damp
        * (0.22 + 0.78 * sun_elev_fade);
    let sheen = G.sun_illum.xyz * spec * mix(vec3f(1.0, 0.76, 0.42), vec3f(1.0, 0.98, 0.86), sun_elev_fade) * (1.0 + 0.55 * wet);

    // Warm golden-green backlit subsurface translucency along the rolling wave crests.
    let backlight = pow(clamp(dot(v, -sun_l), 0.0, 1.0), 2.8) * 0.38 * t * max(sun_vis, 0.22) * far_damp;
    let back = albedo * G.sun_illum.xyz * backlight
        * mix(vec3f(1.0, 0.72, 0.28), vec3f(1.0, 0.90, 0.60), sun_elev_fade);

    let n_amb = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35));
    let irradiance = ambient_irradiance(n_amb);
    let ambient = albedo * (irradiance / PI) * ao;

    // Street/hearth lamps pool warm light on grass blades (skipped entirely in light-free scenes).
    var local = vec3f(0.0);
    if (light_buf.count > 0u) {
        let wet_sheen = clamp((wet - 0.25) / 0.75, 0.0, 1.0);
        let grass_rough = mix(0.72, 0.26, wet_sheen * 0.8);
        let gs = make_surface(albedo, grass_rough, 0.0, ao, n, max(dot(n, v), 1e-3));
        local = eval_local_lights(in.world, n, v, gs) * (0.55 + 0.45 * t);
    }

    let color = max(direct + sheen + back + ambient + local, vec3f(0.0)) * G.exposure.x;
    var o: FsOut;
    o.color = vec4f(color, 1.0);
    o.velocity = in.velocity;
    return o;
}
