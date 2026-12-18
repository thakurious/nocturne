// volumetric_fog.wgsl: 3D volumetric froxel fog (temporal inject -> Beer-Lambert integrate -> fullscreen apply).
// OWNER: lighting / atmosphere. Resources: passes/volumetric_fog.rs.
//
// Three kernels compiled as separate modules (only one kernel's bindings live at a time):
//   KERNEL_VFOG_INJECT    compute (8x8): per froxel (x, y, z) with Halton temporal jitter, evaluate animated
//                         wispy mist density (environment fog + weather mist + height falloff), in-scatter from
//                         sun/moon through key-light shadow cascades and clustered local spot/point lights through
//                         the 16-tile local shadow atlas, ambient sky filler; temporal reproject previous frame's
//                         volume (85% history / 15% current, reset out-of-frustum / camera cuts).
//   KERNEL_VFOG_INTEGRATE compute (8x8): one thread per (x, y) column integrates front-to-back along Z with exact
//                         exponential slice thickness and Beer-Lambert transmittance, writing pre-exposed
//                         in-scattered radiance + transmittance into a 3D Rgba16Float volume.
//   KERNEL_VFOG_APPLY     fullscreen: trilinear lookup of the integrated volume at (uv, log-slice(view depth)) and
//                         blend `scene = scene * transmittance + in_scatter` via Src=One / Dst=SrcAlpha.

#ifdef KERNEL_VFOG_INJECT
#include "lib/hash_noise.wgsl"
#include "lib/color_fog.wgsl"

struct VfogUniform {
    prev_view_proj: mat4x4f,
    camera_pos: vec4f,     // xyz world camera, w near plane
    camera_fwd: vec4f,     // xyz unit forward, w tan(fov_y / 2)
    camera_right: vec4f,   // xyz unit right
    camera_up: vec4f,      // xyz unit up
    sun_dir: vec4f,        // xyz unit towards the key sun/moon
    sun_illum: vec4f,      // xyz key illuminance (klx), w day factor (1 day .. 0 night)
    sky_horizon: vec4f,    // xyz horizon radiance, w base fog density (1/m)
    sky_zenith: vec4f,     // xyz zenith radiance
    ambient_fill: vec4f,   // xyz uniform ambient irradiance (klx)
    wind_frame: vec4f,     // xy world wind (m/s), z time (s), w frame index
    grid: vec4f,           // x W, y H, z D, w aspect
    cfg: vec4f,            // x near fog (m), y far fog (m), z exposure, w history valid (1/0)
    weather: vec4f,        // x rain, y snow, z wetness, w lightning flash
    fog_tuning: vec4f,     // x volumetric ambient scatter scale (Environment::volumetric_ambient_scale), yzw reserved
}

// Mirrors passes/shadows.rs ShadowUniform and shaders/lighting_bindings.wgsl ShadowData.
struct ShadowData {
    view_proj: array<mat4x4f, 5>,
    splits: vec4f,
    params: vec4f,         // x near-cascade count, y 1/map size, z shadow distance, w world layer valid
    texel: vec4f,
    depth_scale: vec4f,
    world: vec4f,          // x world-layer texel, y 1/depth range, z world layer texture index
    spot_view_proj: array<mat4x4f, 16>,
    spot_params: array<vec4f, 16>, // x tile index (-1 empty), y tile uv scale, z texel at 1 m, w depth slope k
}

struct GpuLight {
    pos_radius: vec4f,
    color_kind: vec4f,
    dir_cos: vec4f,
    spot_params: vec4f,
}
struct LightBuffer {
    count: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    lights: array<GpuLight>,
}
struct ClusterBuffer {
    dims: vec4u,
    data: array<u32>,
}

@group(0) @binding(0) var<uniform> su: VfogUniform;
@group(0) @binding(1) var raw_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(2) var hist_tex: texture_3d<f32>;
@group(0) @binding(3) var hist_samp: sampler;
@group(0) @binding(4) var key_shadow_map: texture_depth_2d_array;
@group(0) @binding(5) var local_shadow_atlas: texture_depth_2d;
@group(0) @binding(6) var shadow_samp: sampler_comparison;
@group(0) @binding(7) var<uniform> sh: ShadowData;
@group(0) @binding(8) var<storage, read> light_buf: LightBuffer;
@group(0) @binding(9) var<storage, read> clusters: ClusterBuffer;

const LOCAL_ATLAS_GRID: u32 = 4u;

fn halton(index_in: u32, base: u32) -> f32 {
    var i = max(index_in, 1u);
    var b = base;
    var f = 1.0;
    var r = 0.0;
    for (var k = 0; k < 8; k = k + 1) {
        f = f / f32(b);
        r = r + f * f32(i % b);
        i = i / b;
        if (i == 0u) { break; }
    }
    return r;
}

fn vfog_cluster(uv: vec2f, view_depth: f32) -> u32 {
    let d = clusters.dims;
    let tx = min(u32(clamp(uv.x, 0.0, 0.9999) * f32(d.x)), d.x - 1u);
    let ty = min(u32(clamp(uv.y, 0.0, 0.9999) * f32(d.y)), d.y - 1u);
    let scale = f32(d.z) / log2(320.0 / 0.25);
    let zs = min(u32(max(log2(max(view_depth, 0.25) / 0.25) * scale, 0.0)), d.z - 1u);
    return (zs * d.y + ty) * d.x + tx;
}

// Subtle animated 3D wispy density field in [0.55, 1.45], plus exponential height falloff near the ground.
fn vfog_density(p: vec3f, base: f32, wind: vec2f, time: f32) -> f32 {
    let height = clamp(p.y, -20.0, 160.0);
    let height_term = mix(0.42, 1.25, exp(-max(height, 0.0) / 38.0));
    let drift = wind * time;
    let q = vec3f(p.x + drift.x, p.y * 1.35 + time * 0.08, p.z + drift.y) * 0.052;
    let n0 = std_value_noise3(q);
    let n1 = std_value_noise3(q * 2.17 + vec3f(17.3, 4.1, 7.7));
    let wisp = 0.55 + 0.90 * (0.65 * n0 + 0.35 * n1);
    return max(base * height_term * wisp, 0.0);
}

fn vfog_sun_vis(p: vec3f, view_z: f32) -> f32 {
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
    let c = sh.view_proj[slot] * vec4f(p, 1.0);
    let uv = vec2f(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if (all(uv >= vec2f(0.005)) && all(uv <= vec2f(0.995)) && c.z > 0.0 && c.z < 1.0) {
        return textureSampleCompareLevel(key_shadow_map, shadow_samp, uv, layer, c.z + 0.0005);
    }
    return 1.0;
}

fn vfog_local_tap(tile: u32, uv01: vec2f, ref_depth: f32, tile_scale: f32) -> f32 {
    let ox = f32(tile % LOCAL_ATLAS_GRID) * tile_scale;
    let oy = f32(tile / LOCAL_ATLAS_GRID) * tile_scale;
    let atlas_uv = vec2f(ox, oy) + uv01 * tile_scale;
    return textureSampleCompareLevel(local_shadow_atlas, shadow_samp, atlas_uv, ref_depth);
}

fn vfog_local_shadow(base: u32, is_point: bool, light_pos: vec3f, p: vec3f, dist: f32) -> f32 {
    var slot = base;
    if (is_point) {
        let to_p = p - light_pos;
        let d = to_p / max(dist, 0.05);
        let ad = abs(d);
        var face = 0u;
        if (ad.x >= ad.y && ad.x >= ad.z) {
            face = select(1u, 0u, d.x >= 0.0);
        } else if (ad.y >= ad.z) {
            face = select(3u, 2u, d.y >= 0.0);
        } else {
            face = select(5u, 4u, d.z >= 0.0);
        }
        slot = base + face;
        if (slot >= 16u) { return 1.0; }
    }
    let sp = sh.spot_params[slot];
    if (sp.x < 0.0) { return 1.0; }
    let c = sh.spot_view_proj[slot] * vec4f(p, 1.0);
    if (c.w <= 0.0) { return 1.0; }
    let ndc = c.xyz / c.w;
    let uv01 = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let margin = 2.0 / 512.0;
    if (any(uv01 < vec2f(margin)) || any(uv01 > vec2f(1.0 - margin)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let texel = sp.z * dist;
    let ref_depth = ndc.z + (texel * 0.9 + 0.015) * sp.w / (c.w * c.w);
    return vfog_local_tap(u32(sp.x), uv01, ref_depth, sp.y);
}

fn vfog_local_light(p: vec3f, view_dir: vec3f, uv: vec2f, view_depth: f32) -> vec3f {
    let c = vfog_cluster(uv, view_depth);
    let offset = clusters.data[c * 2u];
    let count = min(clusters.data[c * 2u + 1u], 32u);
    var sum = vec3f(0.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let l = light_buf.lights[clusters.data[offset + i]];
        let to_l = l.pos_radius.xyz - p;
        let d2 = dot(to_l, to_l);
        let r = l.pos_radius.w;
        if (d2 >= r * r) { continue; }
        let dist = sqrt(d2);
        let ldir = to_l / max(dist, 1e-4);
        let x = clamp(dist / max(r, 1e-4), 0.0, 1.0);
        let w = 1.0 - x * x * x * x;
        var atten = (w * w) / max(d2, 0.01);
        if (l.color_kind.w > 0.5) {
            let cos_a = dot(-ldir, l.dir_cos.xyz);
            let t = clamp((cos_a - l.dir_cos.w) * l.spot_params.x, 0.0, 1.0);
            atten = atten * t * t * (3.0 - 2.0 * t);
        }
        if (atten <= 0.0) { continue; }
        var vis = 1.0;
        if (l.spot_params.y >= 0.0) {
            vis = vfog_local_shadow(u32(l.spot_params.y), l.color_kind.w < 0.5, l.pos_radius.xyz, p, dist);
        }
        if (vis <= 0.001) { continue; }
        let cos_v = dot(ldir, view_dir);
        let phase = std_hg_phase(0.35, cos_v);
        sum = sum + l.color_kind.xyz * (atten * vis * phase);
    }
    return sum;
}

@compute @workgroup_size(8, 8, 1)
fn cs_froxel_inject(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec3u(textureDimensions(raw_out));
    if (gid.x >= dims.x || gid.y >= dims.y || gid.z >= dims.z) { return; }
    let W = f32(dims.x);
    let H = f32(dims.y);
    let D = f32(dims.z);
    let near_f = max(su.cfg.x, 0.01);
    let far_f = max(su.cfg.y, near_f * 1.05);
    let log_ratio = log(far_f / near_f);

    let uv = (vec2f(f32(gid.x), f32(gid.y)) + vec2f(0.5)) / vec2f(W, H);
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let tan_y = su.camera_fwd.w;
    let aspect = su.grid.w;
    let cam = su.camera_pos.xyz;
    let fwd = su.camera_fwd.xyz;
    let right = su.camera_right.xyz;
    let up = su.camera_up.xyz;
    let ray = fwd + right * (ndc.x * tan_y * aspect) + up * (ndc.y * tan_y);

    let s = (f32(gid.z) + 0.5) / D;
    let z = near_f * exp(s * log_ratio);
    let p_center = cam + ray * z;

    // Temporal Halton jitter inside the froxel cell (anti-alias shadow/light edges across frames).
    let jidx = (u32(su.wind_frame.w) % 16u) + 1u;
    let jit = vec3f(halton(jidx, 2u), halton(jidx, 3u), halton(jidx, 5u)) - vec3f(0.5);
    let cell_x = 2.0 * z * tan_y * aspect / W;
    let cell_y = 2.0 * z * tan_y / H;
    let cell_z = z * (exp(log_ratio / D) - 1.0);
    let p = p_center + right * (jit.x * cell_x) + up * (jit.y * cell_y) + fwd * (jit.z * cell_z);

    let base_density = max(su.sky_horizon.w, 0.0)
        + su.weather.x * 0.00045
        + su.weather.y * 0.00025;
    let sigma_t = vfog_density(p, base_density, su.wind_frame.xy, su.wind_frame.z);
    let sigma_s = sigma_t * 0.94;

    let view_dir = normalize(cam - p);

    // Ambient sky / urban fill scatter: near-unity in daylight so bright sky keeps its radiance through haze;
    // kept subtle at night so local lamp cones stay moody instead of washing the whole street milky.
    let day = clamp(su.sun_illum.w, 0.0, 1.0);
    let amb_scale = mix(0.045, 0.88, day) * su.fog_tuning.x;
    let amb = su.sky_horizon.xyz * amb_scale
        + su.sky_zenith.xyz * (amb_scale * 0.55)
        + su.ambient_fill.xyz * mix(0.015, 0.08, day)
        + vec3f(0.62, 0.76, 1.0) * (su.weather.w * 0.012);

    // Key sun/moon in-scatter (shadowed by cascades + world layer, Henyey-Greenstein g = 0.45).
    let sdir = su.sun_dir.xyz;
    var sun_src = vec3f(0.0);
    if (dot(sdir, sdir) > 1e-6 && dot(su.sun_illum.xyz, vec3f(1.0)) > 1e-8) {
        let phase = std_hg_phase(0.45, dot(sdir, view_dir));
        let vis = vfog_sun_vis(p, z);
        sun_src = su.sun_illum.xyz * (phase * vis);
    }

    // Local clustered spot/point lights, shadowed through the 16-tile local shadow atlas.
    let local_src = vfog_local_light(p, view_dir, uv, z);

    let source = sigma_s * (amb + sun_src + local_src);
    let cur = vec4f(max(source, vec3f(0.0)), sigma_t);

    var outv = cur;
    if (su.cfg.w > 0.5) {
        let pc = su.prev_view_proj * vec4f(p_center, 1.0);
        if (pc.w > 1e-3) {
            let ndc_p = pc.xyz / pc.w;
            let uv_p = vec2f(ndc_p.x * 0.5 + 0.5, 0.5 - ndc_p.y * 0.5);
            if (all(uv_p >= vec2f(0.0)) && all(uv_p <= vec2f(1.0)) && pc.w >= near_f && pc.w <= far_f) {
                let s_p = log(pc.w / near_f) / log_ratio;
                let prev = textureSampleLevel(hist_tex, hist_samp, vec3f(uv_p, clamp(s_p, 0.0, 1.0)), 0.0);
                if (all(prev == prev)) {
                    outv = cur * 0.15 + prev * 0.85;
                }
            }
        }
    }
    if (any(outv != outv)) { outv = cur; }
    textureStore(raw_out, vec3i(gid), outv);
}
#endif // KERNEL_VFOG_INJECT

#ifdef KERNEL_VFOG_INTEGRATE
struct VfogUniform {
    prev_view_proj: mat4x4f,
    camera_pos: vec4f,
    camera_fwd: vec4f,
    camera_right: vec4f,
    camera_up: vec4f,
    sun_dir: vec4f,
    sun_illum: vec4f,
    sky_horizon: vec4f,
    sky_zenith: vec4f,
    ambient_fill: vec4f,
    wind_frame: vec4f,
    grid: vec4f,
    cfg: vec4f,
    weather: vec4f,
    fog_tuning: vec4f,
}

@group(0) @binding(0) var<uniform> su: VfogUniform;
@group(0) @binding(1) var raw_tex: texture_3d<f32>;
@group(0) @binding(2) var integrated_out: texture_storage_3d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_froxel_integrate(@builtin(global_invocation_id) gid: vec3u) {
    let dims = vec3u(textureDimensions(integrated_out));
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let D = dims.z;
    let near_f = max(su.cfg.x, 0.01);
    let far_f = max(su.cfg.y, near_f * 1.05);
    let growth = exp(log(far_f / near_f) / f32(D));
    let exposure = max(su.cfg.z, 0.0);
    var acc = vec3f(0.0);
    var trans = 1.0;
    var d0 = near_f;
    for (var iz = 0u; iz < D; iz = iz + 1u) {
        let d1 = d0 * growth;
        let dz = d1 - d0;
        let coord = vec3i(i32(gid.x), i32(gid.y), i32(iz));
        let raw = textureLoad(raw_tex, coord, 0);
        let sigma = max(raw.a, 0.0);
        let od = sigma * dz;
        let step_t = exp(-od);
        let weight = select(dz, dz * (1.0 - step_t) / max(od, 1e-5), od > 1e-4);
        acc = acc + trans * max(raw.rgb, vec3f(0.0)) * weight;
        trans = trans * step_t;
        let exposed = clamp(acc * exposure, vec3f(0.0), vec3f(256.0));
        textureStore(integrated_out, coord, vec4f(exposed, clamp(trans, 0.0, 1.0)));
        d0 = d1;
    }
}
#endif // KERNEL_VFOG_INTEGRATE

#ifdef KERNEL_VFOG_APPLY
#include "common.wgsl"
#include "lighting_bindings.wgsl"

@group(3) @binding(0) var fog_volume: texture_3d<f32>;
@group(3) @binding(1) var fog_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4f,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    var o: VsOut;
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    o.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return o;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let dims = vec2i(G.render_size.xy);
    let px = clamp(vec2i(in.pos.xy), vec2i(0), dims - vec2i(1));
    let depth = textureLoad(prepass_depth, px, 0);
    // Viewmodel compressed depth range: leave the weapon unfogged.
    if (depth >= 0.9) {
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }
    let near_f = 0.5;
    let far_f = 110.0;
    let near = max(G.camera_pos.w, 1e-4);
    var view_depth = far_f;
    if (depth > 0.0) {
        view_depth = clamp(near / max(depth, 1e-6), near, far_f);
    }
    if (view_depth <= near_f) {
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }
    let uv = in.pos.xy * G.render_size.zw;
    let s = clamp(log(view_depth / near_f) / log(far_f / near_f), 0.0, 1.0);
    let v = textureSampleLevel(fog_volume, fog_samp, vec3f(uv, s), 0.0);
    let rgb_ok = all(v.rgb == v.rgb);
    let t_ok = v.a == v.a;
    let rgb = select(vec3f(0.0), max(v.rgb, vec3f(0.0)), rgb_ok);
    let trans = clamp(select(1.0, v.a, t_ok), 0.0, 1.0);
    // Blend state: Src = One, Dst = SrcAlpha => scene * transmittance + in_scatter.
    return vec4f(rgb, trans);
}
#endif // KERNEL_VFOG_APPLY
