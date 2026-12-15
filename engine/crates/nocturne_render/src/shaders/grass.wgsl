// grass.wgsl: GPU toroidal world-locked 11-blade fine curved Bézier tussock grass pass. OWNER: wave 5 W5-9e.
//
// Follows the Blueprint Bin guide `grass-rendering--brunosimon-folio-2025`: a fixed population of tussock
// anchors is generated once in `[-radius, radius]` and wrapped around the camera XZ centre with a floor-based
// toroidal period S = 2 * radius, so anchors stay world-locked until they cross the window boundary inside the
// smooth outer fade. Each anchor instance is an 11-blade irregular overlapping fine meadow tussock: every blade
// is a 5-vertex, 3-triangle smooth quadratic Bézier ribbon (55 vertices, 99 indices per instance) built
// procedurally from `vi` (`blade_idx = vi / 5u`, `local_vi = vi % 5u`). A continuous world-space position warp
// breaks any grid rows, blades embed 4 cm below the ground, and the vertex shader frustum-culls and applies
// distance-adaptive blade count/width LOD before doing any Bézier work. Lighting uses the same globals and shadow
// map as forward.wgsl (groups 0 and 1); the sky/fog composite applies aerial perspective over the depth written.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "shadow_sampling.wgsl"

struct GrassUniforms {
    center_radius: vec4f, // xy = window centre XZ, z = radius_m, w = toroidal side S = 2 * radius_m
    map: vec4f,           // xy = patch origin_xz, z = span_m, w = 1 / span_m
    params: vec4f,        // x = grid_n, y = anchor count, zw reserved
};

@group(3) @binding(0) var<uniform> U: GrassUniforms;
@group(3) @binding(1) var height_density: texture_2d<f32>; // Rgba16Float: ground_y, density, height_m, width_m
@group(3) @binding(2) var color_wind: texture_2d<f32>;     // Rgba8Unorm linear: base_rgb, wind_bend
@group(3) @binding(3) var tip_color: texture_2d<f32>;      // Rgba8Unorm linear: tip_rgb
@group(3) @binding(4) var patch_samp: sampler;            // linear clamp sampler for base / tip colour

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
    // Sin-free Dave Hoskins hash: MUCH cheaper than trig on the vertex shader (thousands of blades/frame).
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
// Deterministic per-(tussock, blade) random stream.
fn blade_rand(seed: vec2f, salt: f32) -> f32 {
    return grass_hash(seed + vec2f(salt * 12.9898, salt * 78.233));
}

// Dual-wave rolling wind gust displacement as a fraction of blade height. `bend` is the per-texel wind_bend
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
    @location(6) h_frac: f32,
    @location(7) velocity: vec2f,
    @location(8) cloud_vis: f32,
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
    o.h_frac = 0.0;
    o.velocity = vec2f(0.0);
    o.cloud_vis = 1.0;
    return o;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // 11 slender blades per tussock, 5 vertices per blade: stations t in {0.0, 0.45, 1.0}
    // with local roles 0 base-L, 1 base-R, 2 mid-L, 3 mid-R, 4 tip.
    let blade_idx = in.vi / 5u;
    let local_vi = in.vi % 5u;
    var h_frac = 0.0;
    var side_sign = 0.0;
    if (local_vi == 0u) {
        h_frac = 0.0;
        side_sign = -1.0;
    } else if (local_vi == 1u) {
        h_frac = 0.0;
        side_sign = 1.0;
    } else if (local_vi == 2u) {
        h_frac = 0.45;
        side_sign = -1.0;
    } else if (local_vi == 3u) {
        h_frac = 0.45;
        side_sign = 1.0;
    } else {
        h_frac = 1.0;
        side_sign = 0.0;
    }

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

    // Radius-relative distance-adaptive blade count + widening LOD (decided before any noise / texture work).
    let d_mid = 0.30 * radius;
    let d_far = 0.58 * radius;
    let cam_delta = G.camera_pos.xz - wrapped0;
    let cam_d2 = dot(cam_delta, cam_delta);
    var blade_limit = 11u;
    var width_lod = 1.0;
    if (cam_d2 > d_far * d_far) {
        blade_limit = 3u;
        width_lod = 1.85;
    } else if (cam_d2 > d_mid * d_mid) {
        blade_limit = 6u;
        width_lod = 1.38;
    }
    if (blade_idx >= blade_limit) {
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

    let uv = (wrapped - U.map.xy) * U.map.w;
    if (any(uv < vec2f(0.01)) || any(uv > vec2f(0.99))) {
        return collapsed_vertex();
    }
    let hd = sample_hd(uv);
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

    // Dense meadows / forest beds (density >= 0.70) never punch bare holes: every tussock stays and the
    // wave below modulates height dramatically. Only naturally sparse biomes (density < 0.45, e.g. desert
    // sand, coastal dunes, snowy edges) thin out into scattered full-size tufts via a deterministic keep test.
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
    // meadow dissolves irregularly into the terrain with zero crawling/shimmering (both waves are pure
    // functions of world-space `wrapped`).
    let edge_noise = (wave_macro - 0.5) * (0.28 * radius) + (wave_mid - 0.5) * (0.10 * radius);
    let dist_fade = 1.0 - smoothstep(0.42 * radius, 0.96 * radius, edge_dist + edge_noise);
    if (dist_fade <= 0.001) {
        return collapsed_vertex();
    }
    let h_wave = clamp(wave_macro * 0.55 + wave_mid * 0.35 + wave_micro * 0.10, 0.0, 1.0);
    let height_mul = mix(0.55, 1.32, smoothstep(0.18, 0.82, h_wave));
    let height_m = max(hd.z, 0.0) * height_mul * (0.72 + 0.35 * in.anchor.z) * dist_fade;
    // Width fades with sqrt(dist_fade) so distant blades shorten into low-profile turf instead of
    // turning into thin vertical hairs.
    let width_m = max(hd.w, 0.0) * sqrt(dist_fade);
    if (height_m <= 1e-4 || width_m <= 1e-4) {
        return collapsed_vertex();
    }

    let cw = sample_cw(uv);
    let tip = sample_tip(uv);
    let wind_bend = clamp(cw.a, 0.0, 1.0);
    let t_now = G.time.x;
    let t_prev = G.time.x - G.time.y;

    // Deterministic per-(wrapped, blade_idx) randoms for organic wild blades.
    let bs = wrapped * 3.7 + vec2f(f32(blade_idx) * 17.13, f32(blade_idx) * 9.71);
    let r1 = blade_rand(bs, 1.0);
    let r2 = blade_rand(bs, 2.0);
    let r3 = blade_rand(bs, 3.0);
    let r4 = blade_rand(bs, 4.0);
    let rnd_angle = r1;
    let rnd_radius = r2;
    let rnd_h = r3;
    let rnd_w = r4;
    let rnd_arch = fract(r1 * 17.37 + r2 * 3.91);
    let rnd_bright = fract(r3 * 7.13 + r4 * 5.77);
    let rnd_warm = fract(r2 * 11.11 + r3 * 9.37);

    // Irregular local scatter inside the tussock footprint (radius 0.03..0.32 m) overlapping neighbours;
    // slightly wider (up to 1.15x) across the LOD bands so 6- and 3-blade tussocks stay solid and seamless.
    let lod_t = clamp((cam_d2 - d_mid * d_mid) / max(d_far * d_far - d_mid * d_mid, 1e-4), 0.0, 1.0);
    let blade_r = (0.03 + 0.29 * rnd_radius) * mix(1.0, 1.15, lod_t);
    let blade_ang = rnd_angle * 6.28318530718;
    let blade_off = vec2f(cos(blade_ang), sin(blade_ang));
    let blade_xz = wrapped + blade_off * blade_r;

    // Full 360° irregular arch direction, blended gently with a slow world-space meadow swirl.
    let swirl_ang = grass_value_noise(wrapped * 0.045 + vec2f(3.1, 7.7)) * 9.42477796077;
    let swirl = vec2f(cos(swirl_ang), sin(swirl_ang));
    let lean_dir = normalize(mix(blade_off, swirl, 0.30));
    let outer = clamp(blade_r / 0.32, 0.0, 1.0);
    let arch = mix(0.38, 0.95, clamp(0.55 * rnd_arch + 0.45 * outer, 0.0, 1.0));
    let H = height_m * mix(0.42, 1.45, rnd_h);

    let wind_clump = 0.65 + 0.35 * grass_value_noise(blade_xz * 0.12 + vec2f(4.1, 1.7));
    let wind_now = grass_wind(blade_xz, wind_bend, t_now, wind_clump);
    let wind_prev = grass_wind(blade_xz, wind_bend, t_prev, wind_clump);

    // True quadratic Bézier arch & graceful droop with roots embedded 4 cm below ground.
    let p0 = vec3f(blade_xz.x, ground_y - 0.04, blade_xz.y);
    let p1_now = p0 + vec3f(
        lean_dir.x * (H * arch * 0.38) + wind_now.x * (H * 0.35),
        H * 0.72,
        lean_dir.y * (H * arch * 0.38) + wind_now.y * (H * 0.35),
    );
    let p2_now = p0 + vec3f(
        lean_dir.x * (H * arch * 1.15) + wind_now.x * (H * 1.05),
        H * clamp(1.0 - 0.44 * arch, 0.38, 0.94),
        lean_dir.y * (H * arch * 1.15) + wind_now.y * (H * 1.05),
    );
    let p1_prev = p0 + vec3f(
        lean_dir.x * (H * arch * 0.38) + wind_prev.x * (H * 0.35),
        H * 0.72,
        lean_dir.y * (H * arch * 0.38) + wind_prev.y * (H * 0.35),
    );
    let p2_prev = p0 + vec3f(
        lean_dir.x * (H * arch * 1.15) + wind_prev.x * (H * 1.05),
        H * clamp(1.0 - 0.44 * arch, 0.38, 0.94),
        lean_dir.y * (H * arch * 1.15) + wind_prev.y * (H * 1.05),
    );

    let t = h_frac;
    let omt = 1.0 - t;
    let b0 = omt * omt;
    let b1 = 2.0 * omt * t;
    let b2 = t * t;
    let pos_now = b0 * p0 + b1 * p1_now + b2 * p2_now;
    let pos_prev = b0 * p0 + b1 * p1_prev + b2 * p2_prev;
    let tangent_now = normalize(2.0 * omt * (p1_now - p0) + 2.0 * t * (p2_now - p1_now));

    // Camera-facing ribbon twisted slightly per tussock, with a smooth curved normal from the Bézier tangent.
    var to_cam = G.camera_pos.xz - wrapped;
    let cam_len = length(to_cam);
    to_cam = select(vec2f(0.0, -1.0), to_cam / max(cam_len, 1e-4), cam_len > 1e-4);
    let face_side = vec2f(-to_cam.y, to_cam.x);
    let twist = (in.anchor.w - 0.5) * 0.7 + t * 0.32 * sin(t_now * 1.7 + in.anchor.w * 6.2831853);
    let ct = cos(twist);
    let st = sin(twist);
    let side = vec2f(face_side.x * ct - face_side.y * st, face_side.x * st + face_side.y * ct);
    let side3 = vec3f(side.x, 0.0, side.y);
    var n = cross(side3, tangent_now);
    let nl = length(n);
    n = select(vec3f(0.0, 1.0, 0.0), n / max(nl, 1e-4), nl > 1e-4);

    // True slender meadow blade width (~1.4-2.3 cm at base near camera), tapering finely to a wispy tip.
    let base_width = width_m * (0.85 + 0.45 * rnd_w) * width_lod;
    let half_width = 0.5 * base_width * pow(max(1.0 - t, 0.0), 0.78);
    let lateral = side3 * (side_sign * half_width);
    let world_now = pos_now + lateral;
    let world_prev = pos_prev + lateral;

    // Rich natural colour drifts: warm golden-straw patches through lush olive-emerald meadow / woodland floor,
    // plus ±15% per-blade brightness/warmth micro-variation.
    let dry = smoothstep(0.32, 0.78, grass_value_noise(wrapped * 0.042 + vec2f(17.3, -9.1)));
    let bright = 0.85 + 0.30 * rnd_bright;
    let warm = (rnd_warm - 0.5) * 2.0;
    let warm_mul = vec3f(1.0 + 0.12 * warm, 1.0 + 0.02 * warm, 1.0 - 0.10 * warm);
    let dry_tint = vec3f(1.28, 1.05, 0.58);
    let base_lit = mix(cw.rgb, cw.rgb * dry_tint, dry * 0.46) * warm_mul * bright;
    let tip_lit = mix(tip.rgb, tip.rgb * dry_tint, dry * 0.46) * warm_mul * bright;

    var o: VsOut;
    o.pos = G.view_proj * vec4f(world_now, 1.0);
    o.world = world_now;
    o.base_rgb = base_lit;
    o.tip_rgb = tip_lit;
    o.normal = n;
    o.side = side;
    o.side_sign = side_sign;
    o.h_frac = t;
    // Cloud shadows vary over hundreds of metres: evaluate once per vertex and interpolate across the
    // blade so dense overdraw never pays the 4-octave cloud noise per fragment.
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
    @location(6) h_frac: f32,
    @location(7) velocity: vec2f,
    @location(8) cloud_vis: f32,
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
    let view_vec = G.camera_pos.xyz - in.world;
    let dist = length(view_vec);
    let v = view_vec / max(dist, 1e-4);

    let t = clamp(in.h_frac, 0.0, 1.0);
    let side3 = vec3f(in.side.x, 0.0, in.side.y);
    var n = normalize(in.normal);
    if (dot(n, v) < 0.0) {
        n = -n;
    }
    n = normalize(n + side3 * (in.side_sign * 0.15));
    n = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.72));

    // Gently pull distant blades toward the ground-matched base tone so the outer meadow
    // dissolves seamlessly into the terrain.
    let radius = U.center_radius.z;
    let edge_dist = length(in.world.xz - U.center_radius.xy);
    let far_blend = smoothstep(0.45 * radius, 0.95 * radius, edge_dist);
    let albedo = mix(mix(in.base_rgb, in.tip_rgb, t), in.base_rgb * 1.18, far_blend);
    // Soft root AO so the grass carpet stays close in value to the surrounding terrain at distance.
    let ao = mix(0.50, 1.0, pow(t, 0.6));

    let sun_l = normalize(G.sun_dir.xyz);
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let sun_vis = grass_sun_shadow(in.world, n, view_depth, in.cloud_vis);
    let ndl = max(dot(n, sun_l), 0.0);
    let direct = albedo * (G.sun_illum.xyz / PI) * (ndl * sun_vis * ao);
    // Subtle sunlit sheen on the upper blade tips.
    let h_vec = normalize(sun_l + v);
    let spec = pow(max(dot(n, h_vec), 0.0), 24.0) * 0.18 * t * sun_vis;
    let sheen = G.sun_illum.xyz * spec * vec3f(1.0, 0.98, 0.84);

    // Soft warm translucent backlight when the sun shines through the blade from behind.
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
