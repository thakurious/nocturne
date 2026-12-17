// shafts.wgsl: half-resolution volumetric sun light shafts (crepuscular rays).
// Pass 1 (cs_shafts): screen-space raymarch from the camera to 110 m (or the scene depth hit),
//   1-tap directional shadow visibility + cloud shadow attenuation, exponential height haze and
//   single-scattering transmittance. Stores un-pre-exposed kilonit radiance + linear depth.
// Pass 2 (cs_shafts_blur): depth-aware 3x3 bilateral blur to hide the IGN ray-start jitter.
// Pass 3 (vs/fs_shafts_composite): additive fullscreen composite into the HDR scene colour with a
//   depth-aware 2x2 bilinear upsample from the half-resolution blur buffer.
// Adapted from gokayfem/shader-skills (MIT) worlds/dive/source/src/shaders.js (W_RAYS, W_RBLUR,
// depth-aware upsample) -- see THIRD_PARTY_NOTICES.md.

#ifdef KERNEL_SHAFTS_RAYS
#include "lib/hash_noise.wgsl"
#include "lib/color_fog.wgsl"

struct ShaftUniform {
    inv_view_proj: mat4x4f,
    camera_pos: vec4f,     // xyz world camera, w = near plane
    camera_fwd: vec4f,     // xyz unit camera forward, w = tan(fov_y/2)
    sun_dir: vec4f,        // xyz unit vector towards the (key) sun
    sun_illum: vec4f,      // xyz sun illuminance (klx)
    sky_horizon: vec4f,    // xyz radiance, w = fog density (1/m)
    sky_zenith: vec4f,     // xyz radiance, w = cloud coverage 0..1
    wind_time: vec4f,      // xy world wind (m/s), z time (s)
    render_size: vec4f,    // w, h, 1/w, 1/h (render resolution)
    params: vec4f,         // x steps, y frame index, zw unused
}

// Matches passes/shadows.rs ShadowUniform and lighting_bindings.wgsl ShadowData.
struct ShaftShadowData {
    view_proj: array<mat4x4f, 5>,
    splits: vec4f,
    params: vec4f,     // x near-cascade count, y 1/map size, z shadow distance, w world layer valid
    texel: vec4f,
    depth_scale: vec4f,
    world: vec4f,      // x world-layer texel (m), y 1/depth range, z world layer texture index
    spot_view_proj: array<mat4x4f, 16>,
    spot_params: array<vec4f, 16>,
}

@group(0) @binding(0) var raw_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_samp: sampler_comparison;
@group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var<uniform> su: ShaftUniform;
@group(0) @binding(5) var<uniform> sh: ShaftShadowData;

fn shaft_shadow_coords(slot: u32, p: vec3f) -> vec3f {
    let c = sh.view_proj[slot] * vec4f(p, 1.0);
    return vec3f(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5, c.z);
}

// One hardware comparison tap in the cascade slice containing this sample (or the world layer).
fn shaft_shadow_vis(p: vec3f, view_z: f32) -> f32 {
    let count = u32(sh.params.x);
    if (count == 0u) { return 1.0; }
    var slot = 4u;
    var layer = u32(sh.world.z);
    if (view_z <= sh.splits.x) {
        slot = 0u;
        layer = 0u;
    } else if (count > 1u && view_z <= sh.splits.y) {
        slot = 1u;
        layer = 1u;
    } else if (count > 2u && view_z <= sh.splits.z) {
        slot = 2u;
        layer = 2u;
    } else if (count > 3u && view_z <= sh.splits.w) {
        slot = 3u;
        layer = 3u;
    } else if (sh.params.w <= 0.5) {
        return 1.0;
    }
    let c = shaft_shadow_coords(slot, p);
    if (all(c.xy >= vec2f(0.01)) && all(c.xy <= vec2f(0.99)) && c.z > 0.0 && c.z < 1.0) {
        return textureSampleCompareLevel(shadow_map, shadow_samp, c.xy, layer, c.z + 0.0005);
    }
    return 1.0;
}

// Mirrors cloud_shadow.wgsl's optical-thickness projection onto the cumulus mid-plane, using the
// verified stdlib value noise (no sin() hashing).
fn shaft_cloud_shadow(p: vec3f) -> f32 {
    let coverage = clamp(su.sky_zenith.w, 0.0, 1.0);
    if (coverage <= 0.001) { return 1.0; }
    let light_dir = su.sun_dir.xyz;
    if (abs(light_dir.y) < 0.03) { return 1.0; }
    let h_mid = 3350.0;
    let t = (h_mid - p.y) / light_dir.y;
    if (t <= 0.0) { return 1.0; }
    let q = p.xz + light_dir.xz * t;
    let wind = su.wind_time.xy * su.wind_time.z;
    var v = (q + wind * 40.0) * 0.00018;
    var f = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 4; i = i + 1) {
        f = f + std_value_noise2(v) * amp;
        amp = amp * 0.5;
        v = v * 2.07 + vec2f(37.0, 11.0);
    }
    let dens = clamp((f - (1.0 - coverage)) / max(coverage, 0.05), 0.0, 1.0);
    return mix(1.0, 0.18, clamp(dens * 1.3, 0.0, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_shafts(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2u(textureDimensions(raw_out));
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    if (u32(sh.params.x) == 0u) {
        textureStore(raw_out, vec2i(gid.xy), vec4f(0.0, 0.0, 0.0, 500.0));
        return;
    }

    let out_dims = vec2f(dims);
    let uv = (vec2f(gid.xy) + 0.5) / out_dims;
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let cam = su.camera_pos.xyz;
    let far_h = su.inv_view_proj * vec4f(ndc, 1.0, 1.0);
    let rd = normalize(far_h.xyz / far_h.w - cam);

    let depth_dims = vec2i(textureDimensions(scene_depth));
    let full_px = min(vec2i(gid.xy) * 2, depth_dims - vec2i(1, 1));
    let depth = textureLoad(scene_depth, full_px, 0);
    let near = su.camera_pos.w;
    var scene_lin_depth = 500.0;
    var max_dist = 110.0;
    if (depth > 0.0) {
        let hit_h = su.inv_view_proj * vec4f(ndc, depth, 1.0);
        let world_hit = hit_h.xyz / max(hit_h.w, 1e-6);
        let hit_dist = length(world_hit - cam);
        max_dist = min(hit_dist, 110.0);
        // Alpha carries linear view depth for bilateral edge preservation.
        scene_lin_depth = clamp(near / max(depth, 1e-6), 0.5, 500.0);
    }
    scene_lin_depth = max(scene_lin_depth, 0.5);
    if (max_dist < 0.5) {
        textureStore(raw_out, vec2i(gid.xy), vec4f(0.0, 0.0, 0.0, scene_lin_depth));
        return;
    }

    let steps = max(i32(su.params.x), 1);
    let t0 = 0.5;
    let dt = (max_dist - t0) / f32(steps);
    let jitter = std_ign(vec2f(gid.xy), su.params.y);
    let sun_dir = su.sun_dir.xyz;
    let cos_vs = dot(rd, sun_dir);
    let phase = std_hg_phase(0.72, cos_vs);
    let base_sigma = clamp(max(su.sky_horizon.w, 0.00025), 0.00025, 0.0025);
    let low_sun = 1.0 - smoothstep(0.12, 0.55, sun_dir.y);
    let sigma = base_sigma * mix(0.28, 1.0, low_sun);
    let sun_color = su.sun_illum.xyz * (1.0 / STD_FOG_PI);
    let ray_cos = max(dot(rd, su.camera_fwd.xyz), 0.05);
    // Cloud shadow varies on a kilometre scale, so evaluating it once at the ray midpoint
    // matches the per-sample value to within a fraction of a noise cell and saves the inner loop.
    let cloud_vis = shaft_cloud_shadow(cam + rd * (0.5 * max_dist));
    let coeff = sun_color * (phase * sigma * dt);

    var acc = vec3f(0.0);
    var vis = 1.0;
    for (var i = 0; i < steps; i = i + 1) {
        let t = t0 + (f32(i) + jitter) * dt;
        let p = cam + rd * t;
        // Shadow maps are 2048^2 random taps; sample every second march step and carry the
        // visibility to its neighbour, then let the bilateral blur + TAA smooth the 1-step offset.
        if ((i & 1) == 0) {
            vis = shaft_shadow_vis(p, t * ray_cos) * cloud_vis;
        }
        // Height haze times single-scattering transmittance in one exponential.
        let atten = exp(-max(p.y - cam.y + 8.0, 0.0) * 0.018 - sigma * t);
        acc = acc + coeff * (vis * atten);
    }
    let rgb = min(max(acc, vec3f(0.0)), vec3f(2.5));
    textureStore(raw_out, vec2i(gid.xy), vec4f(rgb, scene_lin_depth));
}

#endif // KERNEL_SHAFTS_RAYS

#ifdef KERNEL_SHAFTS_BLUR
@group(0) @binding(0) var raw_tex: texture_2d<f32>;
@group(0) @binding(1) var blur_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_shafts_blur(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec2i(textureDimensions(raw_tex));
    if (gid.x >= u32(dims.x) || gid.y >= u32(dims.y)) { return; }
    let p = vec2i(gid.xy);
    let mx = dims - vec2i(1, 1);
    let c = textureLoad(raw_tex, p, 0);
    let inv_ca = 1.0 / max(c.a, 0.5);
    var acc = vec3f(0.0);
    var ws = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let r = textureLoad(raw_tex, clamp(p + vec2i(x, y), vec2i(0, 0), mx), 0);
            let w = 1.0 / (0.04 + abs(r.a - c.a) * inv_ca);
            acc = acc + r.rgb * w;
            ws = ws + w;
        }
    }
    textureStore(blur_out, p, vec4f(acc / max(ws, 1e-6), c.a));
}
#endif // KERNEL_SHAFTS_BLUR

#ifdef KERNEL_SHAFTS_COMPOSITE
#include "common.wgsl"
#include "lighting_bindings.wgsl"

@group(3) @binding(0) var shaft_blur: texture_2d<f32>;

struct ShaftsCompOut {
    @builtin(position) pos: vec4f,
}

@vertex
fn vs_shafts_composite(@builtin(vertex_index) i: u32) -> ShaftsCompOut {
    var o: ShaftsCompOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}

// Linear scene view depth; matches the alpha stored by cs_shafts.
fn shaft_full_depth(px: vec2i) -> f32 {
    let d = textureLoad(prepass_depth, px, 0);
    if (d <= 0.0) { return 500.0; }
    return clamp(G.camera_pos.w / max(d, 1e-6), 0.5, 500.0);
}

@fragment
fn fs_shafts_composite(in: ShaftsCompOut) -> @location(0) vec4f {
    let px = vec2i(in.pos.xy);
    let zf = shaft_full_depth(px);
    let dims = vec2i(textureDimensions(shaft_blur));
    let mx = dims - vec2i(1, 1);
    // 2x2 depth-aware bilinear upsample from the half-resolution blur buffer.
    let h = in.pos.xy * 0.5 - 0.5;
    let b = floor(h);
    let f = h - b;
    let bi = vec2i(b);
    var acc = vec3f(0.0);
    var ws = 0.0;
    let inv_z = 1.0 / max(zf, 0.5);
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2i(k & 1, k >> 1);
        let r = textureLoad(shaft_blur, clamp(bi + o, vec2i(0, 0), mx), 0);
        let bw = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let w = (bw + 0.02) / (0.02 + abs(r.a - zf) * inv_z);
        acc = acc + r.rgb * w;
        ws = ws + w;
    }
    let raw = acc / max(ws, 1e-6);
    let finite_rgb = select(vec3f(0.0), raw, raw == raw);
    let safe = min(max(finite_rgb, vec3f(0.0)), vec3f(16.0));
    // Storm lightning flash: illuminate the atmospheric shafts (brighter where the shafts already carry light).
    let flash = clamp(G.weather2.y, 0.0, 1.0);
    let shaft_presence = smoothstep(0.0, 0.04, dot(safe, vec3f(0.3333)));
    let flash_rad = 0.26 / max(G.exposure.x, 1e-4);
    let lit = safe * (1.0 + 3.2 * flash)
        + vec3f(0.55, 0.68, 0.95) * flash * flash_rad * shaft_presence;
    // Raw buffer is un-pre-exposed kilonits; apply the frame's pre-exposure here.
    return vec4f(max(lit, vec3f(0.0)) * G.exposure.x, 0.0);
}
#endif // KERNEL_SHAFTS_COMPOSITE
