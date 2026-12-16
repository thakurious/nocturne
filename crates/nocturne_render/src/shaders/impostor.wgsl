// impostor.wgsl: runtime hemisphere octahedral impostor billboard pass. OWNER: wave 5 W5-9a.
//
// One instanced billboard quad per tree/prop, one draw call per ImpostorId. The vertex shader builds a
// camera-facing basis from the centre->camera direction using the same capture_basis rule as the baker
// (near-vertical uses signed +Z as up reference), and passes unjittered clip coordinates for exact TAA velocity.
// The fragment shader reconstructs the object-space view direction, looks up the continuous octahedral grid
// coordinate, blends the 2x2 neighbouring atlas tiles weighted by alpha (so transparent cells never darken or
// skew the normal), applies the shared alpha cutoff and screen-door fade, rotates the baked object normal by
// the instance yaw and lights it dynamically with the scene sun, shadows, sky ambient, fog pass and exposure.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "surface.wgsl"
#include "pbr.wgsl"
#include "shadow_sampling.wgsl"
#include "ambient.wgsl"
#include "local_lights.wgsl"

struct ImpostorMetaGpu {
    center_radius: vec4f, // xyz object-space centre, w padded radius
    params: vec4f,        // x grid, y tile_size, z yaw_rad, w alpha_cutoff
};
struct ImpostorInstGpu {
    position: vec4f,      // xyz render-space origin, w scale
    prev_position: vec4f, // xyz previous origin, w yaw
    tint: vec4f,          // rgb linear tint, w fade
};

@group(3) @binding(0) var<uniform> IM: ImpostorMetaGpu;
@group(3) @binding(1) var atlas_albedo: texture_2d<f32>;
@group(3) @binding(2) var atlas_normal: texture_2d<f32>;
@group(3) @binding(3) var atlas_samp: sampler;

fn rot_yaw(v: vec3f, yaw: f32) -> vec3f {
    let s = sin(yaw);
    let c = cos(yaw);
    return vec3f(v.x * c + v.z * s, v.y, -v.x * s + v.z * c);
}

struct VsIn {
    @builtin(vertex_index) vi: u32,
    @location(0) position_scale: vec4f,
    @location(1) prev_position_yaw: vec4f,
    @location(2) tint_fade: vec4f,
};
struct VsOut {
    @builtin(position) @invariant pos: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) to_cam: vec3f,
    @location(3) @interpolate(flat) tint: vec3f,
    @location(4) @interpolate(flat) fade: f32,
    @location(5) @interpolate(flat) inst_yaw: f32,
    @location(6) clip_nj: vec4f,
    @location(7) prev_clip_nj: vec4f,
    @location(8) cloud_vis: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var qx = -1.0;
    var qy = -1.0;
    if (in.vi == 1u) {
        qx = 1.0;
        qy = -1.0;
    } else if (in.vi == 2u) {
        qx = 1.0;
        qy = 1.0;
    } else if (in.vi == 3u) {
        qx = -1.0;
        qy = -1.0;
    } else if (in.vi == 4u) {
        qx = 1.0;
        qy = 1.0;
    } else if (in.vi == 5u) {
        qx = -1.0;
        qy = 1.0;
    }

    let center = IM.center_radius.xyz;
    let radius = IM.center_radius.w;
    let position = in.position_scale.xyz;
    let scale = in.position_scale.w;
    let prev_position = in.prev_position_yaw.xyz;
    let inst_yaw = in.prev_position_yaw.w;

    let c_cur = position + rot_yaw(center, inst_yaw) * scale;
    let c_prev = prev_position + rot_yaw(center, inst_yaw) * scale;

    let to_center = G.camera_pos.xyz - c_cur;
    let cd = length(to_center);
    let dir = select(vec3f(0.0, 0.0, 1.0), to_center / max(cd, 1e-5), cd > 1e-5);
    let up_ref = select(vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, select(1.0, -1.0, dir.y < 0.0)), abs(dir.y) > 0.995);
    let right_raw = cross(up_ref, dir);
    let rl = length(right_raw);
    let basis_right = select(vec3f(1.0, 0.0, 0.0), right_raw / max(rl, 1e-5), rl > 1e-5);
    let up_raw = cross(dir, basis_right);
    let ul = length(up_raw);
    let basis_up = select(vec3f(0.0, 1.0, 0.0), up_raw / max(ul, 1e-5), ul > 1e-5);

    let half = radius * scale;
    let offset = basis_right * (qx * half) + basis_up * (qy * half);
    let world = c_cur + offset;
    let prev_world = c_prev + offset;

    var o: VsOut;
    o.pos = G.view_proj * vec4f(world, 1.0);
    o.world = world;
    o.uv = vec2f(qx * 0.5 + 0.5, 0.5 - qy * 0.5);
    o.to_cam = dir;
    o.tint = in.tint_fade.rgb;
    o.fade = in.tint_fade.w;
    o.inst_yaw = inst_yaw;
    o.clip_nj = G.view_proj_nj * vec4f(world, 1.0);
    o.prev_clip_nj = G.prev_view_proj_nj * vec4f(prev_world, 1.0);
    // Cloud shadows vary over hundreds of metres: sample once per billboard vertex, not per fragment.
    o.cloud_vis = cloud_shadow(world);
    return o;
}

struct FsIn {
    @builtin(position) pos: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) to_cam: vec3f,
    @location(3) @interpolate(flat) tint: vec3f,
    @location(4) @interpolate(flat) fade: f32,
    @location(5) @interpolate(flat) inst_yaw: f32,
    @location(6) clip_nj: vec4f,
    @location(7) prev_clip_nj: vec4f,
    @location(8) cloud_vis: f32,
};
struct FsOut {
    @location(0) color: vec4f,
    @location(1) velocity: vec2f,
};

// Single-tap key-light visibility with per-vertex cloud attenuation (same cascade logic as sun_shadow).
fn impostor_sun_shadow(world_pos: vec3f, world_normal: vec3f, view_depth: f32, clouds: f32) -> f32 {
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
    let grid = max(IM.params.x, 2.0);
    let gi = i32(grid);
    let gm1 = f32(max(gi - 1, 1));
    let ts = max(IM.params.y, 1.0);
    let meta_yaw = IM.params.z;
    let cutoff = IM.params.w;

    // Object-space view direction: undo instance yaw, then undo the capture base yaw.
    let dir_inst = rot_yaw(in.to_cam, -in.inst_yaw);
    let dir_bake = rot_yaw(dir_inst, -meta_yaw);
    var f = vec2f(gm1 * 0.5);
    var d = vec3f(dir_bake.x, max(dir_bake.y, 0.0), dir_bake.z);
    let dl = length(d);
    if (dl > 1e-5) {
        d = d / dl;
        let l1 = max(abs(d.x) + abs(d.y) + abs(d.z), 1e-5);
        let ox = d.x / l1;
        let oz = d.z / l1;
        f = vec2f(0.5 * (ox + oz + 1.0) * gm1, 0.5 * (ox - oz + 1.0) * gm1);
        f = clamp(f, vec2f(0.0), vec2f(gm1));
    }

    let i0 = i32(floor(f.x));
    let j0 = i32(floor(f.y));
    let fx = f.x - f32(i0);
    let fy = f.y - f32(j0);
    let inset = 0.5 / ts;
    let lu = clamp(in.uv.x, inset, 1.0 - inset);
    let lv = clamp(in.uv.y, inset, 1.0 - inset);

    var sum_a = 0.0;
    var sum_rgb = vec3f(0.0);
    var sum_n = vec3f(0.0);
    var sum_ao = 0.0;
    let cam_dist = length(G.camera_pos.xyz - in.world);
    if (cam_dist > 160.0) {
        // Distant billboards are a few pixels across: nearest octahedral cell is indistinguishable and
        // saves 6 atlas samples per fragment across thousands of horizon trees.
        let ci = clamp(i0 + select(0, 1, fx > 0.5), 0, gi - 1);
        let cj = clamp(j0 + select(0, 1, fy > 0.5), 0, gi - 1);
        let u = (f32(ci) + lu) / f32(gi);
        let v = (f32(cj) + lv) / f32(gi);
        let sa = textureSampleLevel(atlas_albedo, atlas_samp, vec2f(u, v), 0.0);
        let sn = textureSampleLevel(atlas_normal, atlas_samp, vec2f(u, v), 0.0);
        let wa = sa.a;
        sum_a = wa;
        sum_rgb = wa * sa.rgb;
        sum_n = wa * (sn.rgb * 2.0 - 1.0);
        sum_ao = wa * sn.a;
    } else {
        for (var k = 0u; k < 4u; k = k + 1u) {
            let di = i32(k & 1u);
            let dj = i32(k >> 1u);
            let ci = clamp(i0 + di, 0, gi - 1);
            let cj = clamp(j0 + dj, 0, gi - 1);
            let wx = select(1.0 - fx, fx, di == 1);
            let wy = select(1.0 - fy, fy, dj == 1);
            let w = wx * wy;
            if (w > 0.0) {
                let u = (f32(ci) + lu) / f32(gi);
                let v = (f32(cj) + lv) / f32(gi);
                let sa = textureSampleLevel(atlas_albedo, atlas_samp, vec2f(u, v), 0.0);
                let sn = textureSampleLevel(atlas_normal, atlas_samp, vec2f(u, v), 0.0);
                let wa = w * sa.a;
                sum_a += wa;
                sum_rgb += wa * sa.rgb;
                sum_n += wa * (sn.rgb * 2.0 - 1.0);
                sum_ao += wa * sn.a;
            }
        }
    }
    if (sum_a < cutoff) {
        discard;
    }

    // Screen-door fade: positive = standard fade-out, negative = complementary fade-in.
    if (in.fade > 0.0 && in.fade < 0.999) {
        if (dither_discard(in.fade, in.pos.xy)) { discard; }
    } else if (in.fade < 0.0) {
        if (dither_discard_complementary(-in.fade, in.pos.xy)) { discard; }
    }

    let inv_a = 1.0 / max(sum_a, 1e-4);
    let albedo_s = sum_rgb * inv_a;
    let n_raw = sum_n * inv_a;
    let nl = length(n_raw);
    let n_obj = select(vec3f(0.0, 1.0, 0.0), n_raw / max(nl, 1e-5), nl > 1e-5);
    let ao = clamp(sum_ao * inv_a, 0.0, 1.0);
    let n = normalize(rot_yaw(n_obj, in.inst_yaw));

    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let sun_l = G.sun_dir.xyz;
    let sun_vis = impostor_sun_shadow(in.world, n, view_depth, in.cloud_vis);
    var albedo = season_foliage_tint(albedo_s * in.tint, G.foliage_season_tint.rgb);
    // Upward-facing snow dusting on impostor canopies (blizzard/winter forests read snow-laden).
    let snow_cover = clamp(G.weather2.x, 0.0, 1.0);
    if (snow_cover > 0.1) {
        let snow_mask = snow_cover * (0.26 + 0.74 * smoothstep(0.25, 0.80, n.y));
        albedo = mix(albedo, vec3f(0.78, 0.83, 0.89) * 0.88, snow_mask * 0.90);
    }
    // Matte foliage diffuse (imported leaf cards are rough ~0.8 with tiny specular): cheap Lambert key +
    // backlit transmission + upward-blended ambient cube, matching 3D cutout-foliage tone and luminance.
    let direct = albedo * (G.sun_illum.xyz / PI) * (max(dot(n, sun_l), 0.0) * sun_vis);
    let trans = albedo * G.sun_illum.xyz * max(sun_vis, 0.22) * max(dot(-n, sun_l), 0.0) * 0.30 / PI;
    let n_amb = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.35));
    let ambient = albedo * (ambient_irradiance(n_amb) / PI) * ao_multibounce(ao, albedo);
    let v = normalize(G.camera_pos.xyz - in.world);
    var local = vec3f(0.0);
    if (light_buf.count > 0u) {
        let is = make_surface(albedo, 0.8, 0.0, ao, n, max(dot(n, v), 1e-3));
        local = eval_local_lights(in.world, n, v, is);
    }
    let color = max(direct + trans + ambient + local, vec3f(0.0)) * G.exposure.x;

    let cur_w = select(1e-5, in.clip_nj.w, abs(in.clip_nj.w) > 1e-5);
    let prv_w = select(1e-5, in.prev_clip_nj.w, abs(in.prev_clip_nj.w) > 1e-5);
    let cur = in.clip_nj.xy / cur_w;
    let prv = in.prev_clip_nj.xy / prv_w;
    var o: FsOut;
    o.color = vec4f(color, 1.0);
    o.velocity = (cur - prv) * vec2f(0.5, -0.5);
    return o;
}
