// common.wgsl: group 0 (frame globals, instance buffer, material table) and helpers shared by every scene pass.
// OWNER: render foundation. Layout MUST match globals.rs (GlobalsGpu), culling.rs (InstanceGpu), resources.rs (MaterialGpu).
//
// Conventions: right-handed, +Y up, -Z forward. Reverse-Z infinite projection: depth 1 = near plane, 0 = infinity.
// Velocity = (current uv) - (previous uv), unjittered.

const PI: f32 = 3.14159265359;

struct Globals {
    view: mat4x4f,
    inv_view: mat4x4f,
    proj: mat4x4f,              // jittered
    inv_proj: mat4x4f,          // jittered
    view_proj: mat4x4f,         // jittered (what rasterisation uses)
    inv_view_proj: mat4x4f,     // jittered
    view_proj_nj: mat4x4f,      // UNjittered
    prev_view_proj_nj: mat4x4f, // previous frame, unjittered
    vm_view_proj: mat4x4f,      // viewmodel projection (own FOV) * view, jittered
    vm_view_proj_nj: mat4x4f,
    prev_vm_view_proj_nj: mat4x4f,
    camera_pos: vec4f,          // xyz world position, w = near plane (m)
    camera_fwd: vec4f,          // xyz forward, w = tan(fov_y / 2)
    sun_dir: vec4f,             // xyz unit vector TOWARDS the KEY light (sun by day, moon by night)
    sun_illum: vec4f,           // xyz key-light illuminance (klx), w = 1.0 (legacy; exposure lives in `exposure`)
    sky_zenith: vec4f,          // xyz radiance, w = cloud coverage 0..1
    sky_horizon: vec4f,         // xyz radiance, w = fog density (1/m)
    ground_ambient: vec4f,      // xyz radiance, w = time of day (hours)
    wind: vec4f,                // xy = world XZ wind velocity (m/s)
    render_size: vec4f,         // w, h, 1/w, 1/h  (render resolution)
    output_size: vec4f,         // w, h, 1/w, 1/h  (display resolution)
    jitter: vec4f,              // xy current NDC jitter, zw previous NDC jitter
    time: vec4f,                // x seconds, y dt, z render_scale, w unused
    params: vec4u,              // x frame index, y debug view, z local light count, w shadow cascade count
    quality: vec4u,             // x parallax_quality (0 off, 1 offset, 2 steep/POM), y contact_shadows, z gi_quality, w ssr_quality (Level 0..3)
    exposure: vec4f,            // x PRE-EXPOSURE multiplier (every HDR write multiplies by it), y previous frame's, z EV100, w day factor (1 day .. 0 night)
    celestial_sun: vec4f,       // xyz towards the real sun (may be below the horizon), w = top-of-atmosphere illuminance (klx)
    celestial_moon: vec4f,      // xyz towards the moon, w = moonlight luminance at ground (klx)
    moon_color: vec4f,          // xyz moonlight illuminance at ground (klx RGB)
    ambient_fill: vec4f,        // xyz uniform ambient irradiance fill (klx RGB); already included in ambient_cube
    ambient_cube: array<vec4f, 6>, // ambient irradiance (klx RGB) for normals +X, -X, +Y, -Y, +Z, -Z (lighting.rs)
    gi_origin: array<vec4f, 2>, // probe grids (near, far): xyz world position of probe (0,0,0), w spacing in metres (0 = none)
    gi_params: vec4f,           // x = weight of probe light over the global ambient (0..1)
}

struct InstanceData {
    r0: vec4f, r1: vec4f, r2: vec4f,     // rows of the 3x4 affine world matrix (xyz = basis row, w = translation)
    p0: vec4f, p1: vec4f, p2: vec4f,     // same for last frame
    tint: vec4f,
    material: u32,
    flags: u32,
    emissive: f32,
    batch_id: u32,
}

struct Material {
    base_color: vec4f,
    emissive: vec4f,       // rgb
    params: vec4f,         // x roughness factor, y metallic factor, z uv_scale
    ids: vec4u,            // x texture layer, y kind (0 standard, 1 terrain), z triplanar (0/1), w detail layer
    terrain: vec4u,        // x,y,z = material ids of the three terrain layers
    detail: vec4f,         // x detail_scale (repeats per uv unit / metre), y detail_strength 0..1, z parallax height scale (uv units)
}

@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var<storage, read> instances: array<InstanceData>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;

const FLAG_CAST_SHADOW: u32 = 1u;
const FLAG_VIEWMODEL: u32 = 2u;
const FLAG_NO_CULL: u32 = 4u;
const FLAG_WIND: u32 = 8u;
const FLAG_UNLIT: u32 = 16u;

const DEBUG_LIT: u32 = 0u;
const DEBUG_ALBEDO: u32 = 1u;
const DEBUG_NORMALS: u32 = 2u;
const DEBUG_ROUGHNESS: u32 = 3u;
const DEBUG_METALLIC: u32 = 4u;
const DEBUG_DEPTH: u32 = 5u;
const DEBUG_VELOCITY: u32 = 6u;
const DEBUG_AO: u32 = 7u;
const DEBUG_BATCH: u32 = 8u;
const DEBUG_SUN_SHADOW: u32 = 9u;
const DEBUG_LIGHT_COUNT: u32 = 10u;
const DEBUG_DIRECT_ONLY: u32 = 11u;
const DEBUG_AMBIENT_ONLY: u32 = 12u;
const DEBUG_LOCAL_ONLY: u32 = 13u;

fn inst_pos(i: InstanceData, p: vec3f) -> vec3f {
    let h = vec4f(p, 1.0);
    return vec3f(dot(i.r0, h), dot(i.r1, h), dot(i.r2, h));
}
fn inst_prev_pos(i: InstanceData, p: vec3f) -> vec3f {
    let h = vec4f(p, 1.0);
    return vec3f(dot(i.p0, h), dot(i.p1, h), dot(i.p2, h));
}
fn inst_dir(i: InstanceData, d: vec3f) -> vec3f {
    return vec3f(dot(i.r0.xyz, d), dot(i.r1.xyz, d), dot(i.r2.xyz, d));
}
// Normal transform = inverse transpose of the 3x3, via cofactors (valid for non-uniform scale; mirrored transforms flip via sign(det)).
fn inst_normal(i: InstanceData, n: vec3f) -> vec3f {
    let c0 = vec3f(i.r0.x, i.r1.x, i.r2.x);
    let c1 = vec3f(i.r0.y, i.r1.y, i.r2.y);
    let c2 = vec3f(i.r0.z, i.r1.z, i.r2.z);
    let det = dot(c0, cross(c1, c2));
    let s = select(-1.0, 1.0, det >= 0.0);
    return normalize((cross(c1, c2) * n.x + cross(c2, c0) * n.y + cross(c0, c1) * n.z) * s);
}

fn hash_u32(x: u32) -> u32 {
    var h = x;
    h = h ^ (h >> 16u); h = h * 0x7feb352du;
    h = h ^ (h >> 15u); h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return h;
}
fn hash_color(x: u32) -> vec3f {
    let h = hash_u32(x);
    return vec3f(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0 * 0.8 + 0.1;
}

// Vertex sway for FLAG_WIND instances. `weight` = vertex colour alpha (0 rooted .. 1 free tip).
fn wind_offset(world: vec3f, weight: f32, t: f32) -> vec3f {
    let w = G.wind.xy;
    let speed = length(w);
    let dir = select(vec2f(1.0, 0.0), w / max(speed, 1e-4), speed > 1e-3);
    let phase = t * (1.3 + 0.25 * speed) + dot(world.xz, vec2f(0.35, 0.27));
    let gust = sin(phase) + 0.5 * sin(phase * 2.3 + world.x * 0.7);
    let k = weight * weight * (0.04 + 0.03 * speed);
    return vec3f(dir.x * gust * k, -abs(gust) * weight * weight * 0.015, dir.y * gust * k);
}

struct PosOut {
    world: vec3f,
    clip: vec4f,        // jittered, what the rasteriser sees
    clip_nj: vec4f,     // current, unjittered
    prev_clip_nj: vec4f // previous frame, unjittered
}

// THE position path. Prepass and forward both call this, so depth is bit-identical (depth-equal test).
fn instance_position(inst: InstanceData, local: vec3f, wind_weight: f32) -> PosOut {
    var o: PosOut;
    var world = inst_pos(inst, local);
    var pworld = inst_prev_pos(inst, local);
    if ((inst.flags & FLAG_WIND) != 0u) {
        world = world + wind_offset(world, wind_weight, G.time.x);
        pworld = pworld + wind_offset(pworld, wind_weight, G.time.x - G.time.y);
    }
    o.world = world;
    if ((inst.flags & FLAG_VIEWMODEL) != 0u) {
        var c = G.vm_view_proj * vec4f(world, 1.0);
        // Compress depth into [0.9, 1.0] (reverse-Z: larger = nearer) so the weapon always wins vs the world.
        c.z = c.z * 0.1 + c.w * 0.9;
        o.clip = c;
        o.clip_nj = G.vm_view_proj_nj * vec4f(world, 1.0);
        o.prev_clip_nj = G.prev_vm_view_proj_nj * vec4f(pworld, 1.0);
    } else {
        o.clip = G.view_proj * vec4f(world, 1.0);
        o.clip_nj = G.view_proj_nj * vec4f(world, 1.0);
        o.prev_clip_nj = G.prev_view_proj_nj * vec4f(pworld, 1.0);
    }
    return o;
}

// Unit-test-friendly helpers used by several passes.
fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}
fn linear_to_srgb(c: vec3f) -> vec3f {
    let x = clamp(c, vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(x, vec3f(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3f(0.0031308));
}
fn linearize_depth(d: f32) -> f32 {
    // Reverse-Z infinite: d = near / z_view  =>  z_view = near / d
    return G.camera_pos.w / max(d, 1e-8);
}

// Deterministic 4x4 Bayer screen-door threshold (standard matrix 0..15, centred in [0, 1)).
const BAYER4X4: array<u32, 16> = array<u32, 16>(
     0u,  8u,  2u, 10u,
    12u,  4u, 14u,  6u,
     3u, 11u,  1u,  9u,
    15u,  7u, 13u,  5u,
);
fn bayer4x4(p: vec2u) -> f32 {
    let x = p.x & 3u;
    let y = p.y & 3u;
    return (f32(BAYER4X4[y * 4u + x]) + 0.5) / 16.0;
}

// Standard fade (alpha in [0, 1]): keeps pixels where alpha > threshold.
// Fast path: alpha >= 0.999 never discards.
fn dither_discard(alpha: f32, frag_xy: vec2f) -> bool {
    if (alpha >= 0.999) { return false; }
    if (alpha <= 0.001) { return true; }
    return alpha <= bayer4x4(vec2u(frag_xy));
}

// Complementary fade-in (alpha in [0, 1]): keeps pixels where (1 - alpha) <= threshold.
// Exact partition with dither_discard(1.0 - alpha, frag_xy): zero gaps, zero overlap.
fn dither_discard_complementary(alpha: f32, frag_xy: vec2f) -> bool {
    if (alpha >= 0.999) { return false; }
    if (alpha <= 0.001) { return true; }
    return (1.0 - alpha) > bayer4x4(vec2u(frag_xy));
}
