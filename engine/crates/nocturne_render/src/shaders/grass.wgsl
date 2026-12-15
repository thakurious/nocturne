// grass.wgsl: GPU toroidal world-locked Bézier grass pass. OWNER: wave 5 W5-8.
//
// Follows the Blueprint Bin guide `grass-rendering--brunosimon-folio-2025`: a fixed population of blades is
// wrapped around the camera XZ centre with a floor-based toroidal period S = 2 * radius, so anchors stay
// world-locked until they cross the window boundary and then jump one period inside the smooth outer fade.
// Each instance is a 5-vertex, 3-triangle curved tapered ribbon built procedurally from `vi`; no alpha test
// and no texture overdraw. Lighting uses the same globals + shadow map as forward.wgsl (groups 0 and 1); the
// sky/fog composite pass applies aerial perspective over the depth written by this pass.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "shadow_sampling.wgsl"

struct GrassUniforms {
    center_radius: vec4f, // xy = window centre XZ, z = radius_m, w = toroidal side S = 2 * radius_m
    map: vec4f,           // xy = patch origin_xz, z = span_m, w = 1 / span_m
    params: vec4f,        // x = grid_n, y = blade count, zw reserved
};

@group(3) @binding(0) var<uniform> U: GrassUniforms;
@group(3) @binding(1) var height_density: texture_2d<f32>; // Rgba32Float: ground_y, density, height_m, width_m
@group(3) @binding(2) var color_wind: texture_2d<f32>;     // Rgba8Unorm linear: base_rgb, wind_bend
@group(3) @binding(3) var tip_color: texture_2d<f32>;      // Rgba8Unorm linear: tip_rgb

fn hd_texel(q: vec2i) -> vec4f {
    let dims = vec2i(textureDimensions(height_density));
    return textureLoad(height_density, clamp(q, vec2i(0), dims - vec2i(1)), 0);
}
fn sample_hd(uv: vec2f) -> vec4f {
    let dims = vec2f(textureDimensions(height_density));
    let p = uv * dims - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = fract(p);
    let a = hd_texel(i);
    let b = hd_texel(i + vec2i(1, 0));
    let c = hd_texel(i + vec2i(0, 1));
    let d = hd_texel(i + vec2i(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
fn cw_texel(q: vec2i) -> vec4f {
    let dims = vec2i(textureDimensions(color_wind));
    return textureLoad(color_wind, clamp(q, vec2i(0), dims - vec2i(1)), 0);
}
fn sample_cw(uv: vec2f) -> vec4f {
    let dims = vec2f(textureDimensions(color_wind));
    let p = uv * dims - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = fract(p);
    let a = cw_texel(i);
    let b = cw_texel(i + vec2i(1, 0));
    let c = cw_texel(i + vec2i(0, 1));
    let d = cw_texel(i + vec2i(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
fn tip_texel(q: vec2i) -> vec4f {
    let dims = vec2i(textureDimensions(tip_color));
    return textureLoad(tip_color, clamp(q, vec2i(0), dims - vec2i(1)), 0);
}
fn sample_tip(uv: vec2f) -> vec4f {
    let dims = vec2f(textureDimensions(tip_color));
    let p = uv * dims - vec2f(0.5);
    let i = vec2i(floor(p));
    let f = fract(p);
    let a = tip_texel(i);
    let b = tip_texel(i + vec2i(1, 0));
    let c = tip_texel(i + vec2i(0, 1));
    let d = tip_texel(i + vec2i(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn grass_hash(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453123);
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

// Dual-wave rolling wind gust displacement as a fraction of blade height. `bend` is the per-texel wind_bend
// value (0..1); zero wind speed stops all sway completely.
fn grass_wind(xz: vec2f, bend: f32, t: f32) -> vec2f {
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
    let clump = 0.65 + 0.35 * grass_value_noise(xz * 0.12 + vec2f(4.1, 1.7));
    let amp = (0.10 + 0.11 * min(speed, 10.0)) * bend * clump;
    return (dir * gust + side * wave_b * 0.18) * amp;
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
    return o;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    // Local ribbon vertex roles: base-L, base-R, mid-L, mid-R, tip.
    var h_frac = 0.0;
    var side_sign = 0.0;
    if (in.vi == 0u) {
        h_frac = 0.0;
        side_sign = -1.0;
    } else if (in.vi == 1u) {
        h_frac = 0.0;
        side_sign = 1.0;
    } else if (in.vi == 2u) {
        h_frac = 0.5;
        side_sign = -1.0;
    } else if (in.vi == 3u) {
        h_frac = 0.5;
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
    let wrapped = center + (rel - floor(rel / s) * s) - vec2f(0.5 * s);

    let uv = (wrapped - U.map.xy) * U.map.w;
    if (any(uv < vec2f(0.01)) || any(uv > vec2f(0.99))) {
        return collapsed_vertex();
    }
    let hd = sample_hd(uv);
    let density = clamp(hd.y, 0.0, 1.0);
    if (density < 0.04) {
        return collapsed_vertex();
    }
    let edge_dist = length(wrapped - center);
    let dist_fade = 1.0 - smoothstep(0.68 * radius, 0.96 * radius, edge_dist);
    let scale = density * dist_fade;
    if (scale <= 0.001) {
        return collapsed_vertex();
    }
    let ground_y = hd.x;
    let height_m = max(hd.z, 0.0) * (0.4 + 0.6 * in.anchor.z) * scale;
    let width_m = max(hd.w, 0.0) * scale;
    if (height_m <= 1e-4 || width_m <= 1e-4) {
        return collapsed_vertex();
    }

    let cw = sample_cw(uv);
    let tip = sample_tip(uv);
    let wind_bend = clamp(cw.a, 0.0, 1.0);
    let t_now = G.time.x;
    let t_prev = G.time.x - G.time.y;
    let wind_now = grass_wind(wrapped, wind_bend, t_now);
    let wind_prev = grass_wind(wrapped, wind_bend, t_prev);

    let base_pos = vec3f(wrapped.x, ground_y, wrapped.y);
    var to_cam = G.camera_pos.xz - wrapped;
    let cam_dist = length(to_cam);
    to_cam = select(vec2f(0.0, -1.0), to_cam / max(cam_dist, 1e-4), cam_dist > 1e-4);
    // Camera-facing ribbon with a slight per-blade camera-facing twist along its height.
    let face_side = vec2f(-to_cam.y, to_cam.x);
    let twist = (in.anchor.w - 0.5) * 0.85 + h_frac * 0.32 * sin(t_now * 1.7 + in.anchor.w * 6.2831853);
    let ct = cos(twist);
    let st = sin(twist);
    let side = vec2f(face_side.x * ct - face_side.y * st, face_side.x * st + face_side.y * ct);

    // Clump variation + Ghost of Tsushima style quadratic Bézier bend: horizontal offset grows as h^2.
    let lean_dir = vec2f(cos(in.anchor.w * 6.2831853), sin(in.anchor.w * 6.2831853));
    let static_lean = lean_dir * ((0.10 + 0.16 * in.anchor.z) * height_m);
    let bend_h = h_frac * h_frac;
    let offset_now = (static_lean + wind_now * height_m) * bend_h;
    let offset_prev = (static_lean + wind_prev * height_m) * bend_h;
    let vertical = height_m * h_frac * (1.0 - 0.12 * bend_h);
    let half_width = width_m * 0.5 * mix(1.0, 0.35, h_frac);
    let lateral = vec3f(side.x, 0.0, side.y) * (side_sign * half_width);

    let world_now = base_pos + vec3f(offset_now.x, vertical, offset_now.y) + lateral;
    let world_prev = base_pos + vec3f(offset_prev.x, vertical, offset_prev.y) + lateral;

    var o: VsOut;
    o.pos = G.view_proj * vec4f(world_now, 1.0);
    o.world = world_now;
    o.base_rgb = cw.rgb;
    o.tip_rgb = tip.rgb;
    o.normal = normalize(vec3f(to_cam.x * 0.65, 0.85, to_cam.y * 0.65));
    o.side = side;
    o.side_sign = side_sign;
    o.h_frac = h_frac;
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
};
struct FsOut {
    @location(0) color: vec4f,
    @location(1) velocity: vec2f,
};

fn grass_ambient_irradiance(n: vec3f) -> vec3f {
    let n2 = n * n;
    let ix = select(0u, 1u, n.x < 0.0);
    let iy = select(2u, 3u, n.y < 0.0);
    let iz = select(4u, 5u, n.z < 0.0);
    return n2.x * G.ambient_cube[ix].xyz + n2.y * G.ambient_cube[iy].xyz + n2.z * G.ambient_cube[iz].xyz;
}

@fragment
fn fs_main(in: FsIn, @builtin(front_facing) front_facing: bool) -> FsOut {
    let view_vec = G.camera_pos.xyz - in.world;
    let dist = length(view_vec);
    let v = view_vec / max(dist, 1e-4);

    let t = clamp(in.h_frac, 0.0, 1.0);
    let side3 = vec3f(in.side.x, 0.0, in.side.y);
    var n = normalize(in.normal + side3 * (in.side_sign * 0.35));
    if (!front_facing) {
        n = normalize(n - side3 * (in.side_sign * 0.35));
    }
    n = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.22));
    if (dot(n, v) < 0.0) {
        n = -n;
    }

    let albedo = mix(in.base_rgb, in.tip_rgb, t);
    let ao = mix(0.45, 1.0, t);

    let sun_l = normalize(G.sun_dir.xyz);
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let sun_vis = sun_shadow(in.world, n, view_depth);
    let ndl = max(dot(n, sun_l), 0.0);
    let direct = albedo * (G.sun_illum.xyz / PI) * (ndl * sun_vis * ao);

    // Warm translucent backlight when the sun shines through the blade from behind.
    let backlight = pow(clamp(dot(v, -sun_l), 0.0, 1.0), 3.0) * 0.35 * t;
    let back = albedo * G.sun_illum.xyz * sun_vis * backlight * mix(vec3f(1.0), vec3f(1.0, 0.88, 0.62), 0.5);

    let n_amb = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35));
    let irradiance = grass_ambient_irradiance(n_amb);
    let ambient = albedo * (irradiance / PI) * ao;

    let color = max(direct + back + ambient, vec3f(0.0)) * G.exposure.x;
    var o: FsOut;
    o.color = vec4f(color, 1.0);
    o.velocity = in.velocity;
    return o;
}
