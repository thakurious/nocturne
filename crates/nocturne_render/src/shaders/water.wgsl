// water.wgsl: water surface shading. OWNER: wave 4 water task (docs/wave4/W1-water.md section C).
// Groups 0 (frame) and 1 (lighting, bound to depth_copy as prepass_depth) come from the renderer; group 3 is
// the pass-private water bind group.
#include "common.wgsl"
#include "lighting_bindings.wgsl"
#include "surface.wgsl"
#include "pbr.wgsl"
#include "sky_model.wgsl"
#include "shadow_sampling.wgsl"
#include "local_lights.wgsl"
#include "ambient.wgsl"

struct WaterBody {
    level_scale: vec4f,    // x still level, y wave_scale, zw snapped mesh centre XZ
    center_extent: vec4f,  // xy centre XZ, zw half extent XZ (infinite for open sea)
    absorption: vec4f,     // xyz absorption 1/m, w debug mode (1 = foam mask, 2 = raw diagnostics)
    extinction: vec4f,     // xyz absorption + scattering 1/m
    scatter_ratio: vec4f,  // xyz scattering / (absorption + scattering)
    slope_var: vec4f,      // per band slope variance * wave_scale^2
    base_alpha_sq: vec4f,  // x base GGX alpha^2 from missing slope variance
};

@group(3) @binding(0) var<uniform> body: WaterBody;
@group(3) @binding(1) var scene_copy: texture_2d<f32>;
@group(3) @binding(2) var depth_copy: texture_depth_2d;
@group(3) @binding(3) var band_disp: texture_2d_array<f32>;
@group(3) @binding(4) var band_deriv: texture_2d_array<f32>;
@group(3) @binding(5) var foam_noise: texture_2d<f32>;
@group(3) @binding(6) var band_samp: sampler;
@group(3) @binding(7) var foam_history: texture_2d<f32>;

// Key-light visibility computed once per fragment and reused by the reflection sun highlight.
var<private> WATER_SUN_VIS: f32 = 1.0;
var<private> WATER_VIEW: vec3f = vec3f(0.0, 0.0, 1.0);
var<private> WATER_FRESNEL: f32 = 0.02;
var<private> WATER_NORMAL: vec3f = vec3f(0.0, 1.0, 0.0);
var<private> WATER_NDOTV: f32 = 1.0;

fn band_tile(b: i32) -> f32 {
    if (b == 0) { return 256.0; }
    if (b == 1) { return 61.0; }
    if (b == 2) { return 17.0; }
    return 4.3;
}
fn band_shortest(b: i32) -> f32 {
    if (b == 0) { return 30.0; }
    if (b == 1) { return 8.0; }
    if (b == 2) { return 2.0; }
    return 0.25;
}

struct VsIn {
    @location(0) xz: vec2f,
    @location(1) cell: f32,
};
struct VsOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) rest_xz: vec2f,
    @location(2) velocity: vec2f,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let rest_xz = in.xz + body.level_scale.zw;
    let scale = body.level_scale.y;
    var d = vec3f(0.0);
    if (scale != 0.0) {
        for (var b = 0; b < 4; b = b + 1) {
            // A band only moves geometry where its shortest wavelength has at least 4 samples per cell.
            if (in.cell * 4.0 <= band_shortest(b) + 1e-4) {
                let uv = rest_xz / band_tile(b);
                d += textureSampleLevel(band_disp, band_samp, uv, i32(b), 0.0).xyz * scale;
            }
        }
    }
    let still = vec3f(rest_xz.x, body.level_scale.x, rest_xz.y);
    let world = vec3f(rest_xz.x + d.x, body.level_scale.x + d.y, rest_xz.y + d.z);
    var o: VsOut;
    o.clip = G.view_proj * vec4f(world, 1.0);
    o.world = world;
    o.rest_xz = rest_xz;
    // Velocity of the still surface point, computed like prepass.wgsl from unjittered current/previous clips.
    let cur = G.view_proj_nj * vec4f(still, 1.0);
    let prv = G.prev_view_proj_nj * vec4f(still, 1.0);
    o.velocity = (cur.xy / cur.w - prv.xy / prv.w) * vec2f(0.5, -0.5);
    return o;
}

struct FsIn {
    @builtin(position) pos: vec4f,
    @location(0) world: vec3f,
    @location(1) rest_xz: vec2f,
    @location(2) velocity: vec2f,
};
struct FsOut {
    @location(0) color: vec4f,
    @location(1) velocity: vec2f,
};

const F0_WATER: f32 = 0.02;

fn pow5(x: f32) -> f32 {
    let x2 = x * x;
    return x2 * x2 * x;
}

fn shore_lace(base: vec2f) -> f32 {
    let n1 = textureSampleLevel(foam_noise, band_samp, base * 0.65, 0.0).r;
    let n2 = textureSampleLevel(foam_noise, band_samp, base * 1.55 + vec2f(0.37, 0.61), 0.0).g;
    let n3 = textureSampleLevel(foam_noise, band_samp, base * 0.42 + vec2f(0.13, 0.77), 0.0).b;
    return n1 * 0.50 + n2 * 0.30 + n3 * 0.20;
}

fn foam_cell(p: vec2f, tile_m: f32) -> f32 {
    return textureSampleLevel(foam_noise, band_samp, p / tile_m, 0.0).a;
}
fn water_fresnel(n_dot_v: f32) -> f32 {
    return F0_WATER + (1.0 - F0_WATER) * pow5(1.0 - clamp(n_dot_v, 0.0, 1.0));
}

// Cheap daytime reflection of the sky dome (same shape as ambient_radiance, sqrt instead of pow, scaled to the
// visible sky LUT; the mirror test checks the scale). Twilight/night uses water_sky() with the real LUTs.
fn day_sky(dir: vec3f) -> vec3f {
    let up = clamp(dir.y, 0.0, 1.0);
    let sky = mix(G.sky_horizon.xyz, G.sky_zenith.xyz, sqrt(up));
    return sky; // the 2.83 factor that stood here until 15 Dec 2026 compensated for a sky drawn too bright (fixed in sky_luts.wgsl)
}

// Visible sky in `dir` for the water reflection: the same sky-view LUTs the sky pass uses, but only sampling
// the sun/moon LUT that actually contributes (at noon only one of the two), and applying the same night dimming.
fn water_sky(dir: vec3f) -> vec3f {
    var col = vec3f(0.0);
    let twilight = smoothstep(-0.31, -0.10, G.celestial_sun.y);
    if (twilight > 0.001 && G.celestial_sun.w > 0.0) {
        col += sample_sky_view(sky_lut_ab, 0, dir, G.celestial_sun.xyz) * G.celestial_sun.w * twilight;
    }
    if (dot(G.moon_color.xyz, vec3f(1.0)) > 1.0e-5) {
        col += sample_sky_view(sky_lut_ab, 1, dir, G.celestial_moon.xyz) * G.moon_color.xyz;
    }
    let night = clamp(1.0 - G.exposure.w, 0.0, 1.0);
    if (night > 0.001) {
        let lum = dot(col, vec3f(0.2126, 0.7152, 0.0722));
        col = mix(col, mix(vec3f(lum), col, 0.55) * 0.42, night);
    }
    return max(col, vec3f(0.0));
}

// Reflection lookup: sky dome, sun highlight and local-light glints, with Fresnel applied. The lighting owner
// will replace the body with screen-space reflections later; keep the signature.
fn water_reflection(dir: vec3f, roughness: f32, world_pos: vec3f) -> vec3f {
    let v = WATER_VIEW;
    let n = WATER_NORMAL;
    let n_dot_v = WATER_NDOTV;
    let f = water_fresnel(n_dot_v);
    // What the surface mirrors: the scene where a screen-space ray finds it, the sky everywhere else.
    let hit = water_scene_reflection(world_pos, dir, roughness);
    let sky_rgb = mix(water_sky(dir), hit.rgb, hit.a);
    let sky = sky_rgb * f;

    let sun_l = G.sun_dir.xyz;
    let n_dot_l = max(dot(n, sun_l), 0.0);
    var sun_spec = vec3f(0.0);
    if (n_dot_l > 0.0) {
        let h = normalize(v + sun_l);
        let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
        let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
        // `roughness` carries GGX alpha (sqrt of alpha^2 = slope variance), which is d_ggx's second parameter.
        let a = max(roughness, 1e-4);
        let f_sun = vec3f(F0_WATER + (1.0 - F0_WATER) * pow5(1.0 - v_dot_h));
        // WATER_SUN_VIS is the surface's sun_shadow() value (which already folds in cloud_shadow).
        sun_spec = d_ggx(n_dot_h, a) * v_smith_ggx(n_dot_v, n_dot_l, a) * f_sun * n_dot_l * G.sun_illum.xyz * WATER_SUN_VIS;
    }

    // Lamps and muzzle flashes glint on the water: specular-only water surface for the local-light BRDF.
    var ls: Surface;
    ls.albedo = vec3f(0.0);
    // Surface.roughness is perceptual roughness in pbr.wgsl (alpha = roughness^2).
    ls.roughness = clamp(sqrt(max(roughness, 0.002)), 0.045, 1.0);
    ls.metallic = 0.0;
    ls.ao = 1.0;
    ls.f0 = vec3f(F0_WATER);
    ls.diffuse = vec3f(0.0);
    ls.ng = n;
    ls.energy_comp = vec3f(1.0);
    ls.dfg = vec2f(0.0);
    let local = eval_local_lights(world_pos, n, v, ls);
    return sky + sun_spec + local;
}

fn sample_depth_raw(uv: vec2f) -> f32 {
    let dims = vec2i(G.render_size.xy);
    let px = clamp(vec2i(uv * G.render_size.xy), vec2i(0), dims - vec2i(1));
    return textureLoad(depth_copy, px, 0);
}

fn reconstruct_world(uv: vec2f, depth: f32) -> vec3f {
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let p = G.inv_view_proj * vec4f(ndc, depth, 1.0);
    return p.xyz / max(p.w, 1e-8);
}

// Screen-space reflection of the opaque scene in the water (lighting owner, 15 Dec 2026). Marches the mirror ray
// through the depth copy taken before the water was drawn; where it passes behind something that is on screen,
// the colour copy at that pixel is what the water shows. rgb = radiance (kilonits), a = confidence (0 = no hit:
// the caller shows the sky). Quality from `G.quality.w` (0 off).
fn water_scene_reflection(world_pos: vec3f, dir: vec3f, roughness: f32) -> vec4f {
    let q = G.quality.w;
    // Rough water scatters the mirror image over many directions: a single ray would be a lie.
    if (q == 0u || dir.y <= 0.0 || roughness > 0.12) { return vec4f(0.0); }
    let steps = 8u + q * 8u;
    let reach = 90.0;
    var prev_t = 0.0;
    var t = 0.25;
    var hit_uv = vec2f(0.0);
    var found = false;
    for (var i = 0u; i < steps; i = i + 1u) {
        let p = world_pos + dir * t;
        let clip = G.view_proj * vec4f(p, 1.0);
        if (clip.w <= 0.0) { break; }
        let ndc = clip.xyz / clip.w;
        let uv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0) { break; }
        let d = sample_depth_raw(uv);
        // Reverse-Z: larger is nearer. The ray point is behind what the camera sees at this pixel.
        if (d > ndc.z && d > 0.0) {
            // Accept only if the surface found is near the ray (not something far in front hiding the ray).
            let sp = reconstruct_world(uv, d);
            let gap = distance(sp, p);
            if (gap < 0.6 + 0.35 * (t - prev_t)) {
                // Two bisection steps between the last free sample and this one sharpen the contact.
                var lo = prev_t;
                var hi = t;
                for (var k = 0u; k < 3u; k = k + 1u) {
                    let mid = 0.5 * (lo + hi);
                    let pm = world_pos + dir * mid;
                    let cm = G.view_proj * vec4f(pm, 1.0);
                    let nm = cm.xyz / max(cm.w, 1e-6);
                    let um = vec2f(nm.x * 0.5 + 0.5, 0.5 - nm.y * 0.5);
                    if (sample_depth_raw(um) > nm.z) { hi = mid; hit_uv = um; } else { lo = mid; }
                }
                if (hit_uv.x == 0.0 && hit_uv.y == 0.0) { hit_uv = uv; }
                found = true;
            }
            break;
        }
        prev_t = t;
        t = t * 1.45 + 0.2;
        if (t > reach) { break; }
    }
    if (!found) { return vec4f(0.0); }
    let c = textureSampleLevel(scene_copy, lin_samp, hit_uv, 0.0).rgb / max(G.exposure.x, 1e-9);
    // Fade toward the screen edges (the ray is about to lose its information) and as the water roughens.
    let e = min(min(hit_uv.x, 1.0 - hit_uv.x), min(hit_uv.y, 1.0 - hit_uv.y));
    let edge = smoothstep(0.0, 0.08, e);
    let smooth_w = 1.0 - smoothstep(0.05, 0.12, roughness);
    return vec4f(max(c, vec3f(0.0)), edge * smooth_w);
}

fn sanitize(c: vec3f) -> vec3f {
    let x = max(c, vec3f(0.0));
    let ok = (x.x == x.x) && (x.y == x.y) && (x.z == x.z) && (x.x < 1e30) && (x.y < 1e30) && (x.z < 1e30);
    return select(vec3f(0.0), x, ok);
}

@fragment
fn fs_main(in: FsIn) -> FsOut {
    LIGHT_FRAG = in.pos;
    let uv0 = in.pos.xy * G.render_size.zw;

    // Bounded bodies (pond) discard outside their XZ rectangle. Only the bounded pipeline contains discard so
    // the open-sea pipeline keeps early depth testing (discard disables it and costs about 0.3 ms).
#ifdef BOUNDED
    let rel = in.world.xz - body.center_extent.xy;
    let ext = body.center_extent.zw;
    if (abs(rel.x) > ext.x || abs(rel.y) > ext.y) {
        discard;
    }
#endif

    let v = normalize(G.camera_pos.xyz - in.world);
    WATER_VIEW = v;
    let view_ray = -v;
    let view_depth = dot(in.world - G.camera_pos.xyz, G.camera_fwd.xyz);
    let scale_w = body.level_scale.y;

    // ---- 1. Normal and roughness from the four band derivative tiles, distance-faded.
    var d_dy_dx = 0.0;
    var d_dy_dz = 0.0;
    var d_dx_dx = 0.0;
    var d_dz_dz = 0.0;
    var d_dx_dz = 0.0;
    // Smooth normal for refraction: only the long waves (bands 0 and 1, plus 30 percent of band 2) shift the
    // bed sample, so short ripples do not tear the refracted image into per-pixel streaks.
    var s_dy_dx = 0.0;
    var s_dy_dz = 0.0;
    var s_dx_dx = 0.0;
    var s_dz_dz = 0.0;
    var s_dx_dz = 0.0;
    var band2_fade = 1.0;
    var band3_fade = 1.0;
    var wave_elev = 0.0;
    var roughness_sq = body.base_alpha_sq.x;
    let tan_half_fov = G.camera_fwd.w;
    let pixel_world = max(view_depth, 0.0) * 2.0 * tan_half_fov / max(G.render_size.y, 1.0);
    let footprint = pixel_world / max(abs(view_ray.y), 0.15);
    // Unrolled over the four bands so tile lengths / shortest wavelengths are constants (no divisions).
    {
        let fade = 1.0 - smoothstep(0.25, 0.5, footprint * (1.0 / 30.0));
        if (fade > 0.001) {
            let uv_b = in.rest_xz * (1.0 / 256.0);
            let deriv = textureSampleLevel(band_deriv, band_samp, uv_b, 0, 0.0);
            let disp = textureSampleLevel(band_disp, band_samp, uv_b, 0, 0.0);
            wave_elev += disp.y * scale_w;
            let k = fade * scale_w;
            d_dy_dx += deriv.x * k;
            d_dy_dz += deriv.y * k;
            d_dx_dx += deriv.z * k;
            d_dz_dz += deriv.w * k;
            d_dx_dz += disp.w * k;
            s_dy_dx += deriv.x * k;
            s_dy_dz += deriv.y * k;
            s_dx_dx += deriv.z * k;
            s_dz_dz += deriv.w * k;
            s_dx_dz += disp.w * k;
        }
        roughness_sq += (1.0 - fade) * body.slope_var.x;
    }
    {
        let fade = 1.0 - smoothstep(0.25, 0.5, footprint * (1.0 / 8.0));
        if (fade > 0.001) {
            let uv_b = in.rest_xz * (1.0 / 61.0);
            let deriv = textureSampleLevel(band_deriv, band_samp, uv_b, 1, 0.0);
            let disp = textureSampleLevel(band_disp, band_samp, uv_b, 1, 0.0);
            wave_elev += disp.y * scale_w;
            let k = fade * scale_w;
            d_dy_dx += deriv.x * k;
            d_dy_dz += deriv.y * k;
            d_dx_dx += deriv.z * k;
            d_dz_dz += deriv.w * k;
            d_dx_dz += disp.w * k;
            s_dy_dx += deriv.x * k;
            s_dy_dz += deriv.y * k;
            s_dx_dx += deriv.z * k;
            s_dz_dz += deriv.w * k;
            s_dx_dz += disp.w * k;
        }
        roughness_sq += (1.0 - fade) * body.slope_var.y;
    }
    {
        let fade = 1.0 - smoothstep(0.25, 0.5, footprint * 0.5);
        band2_fade = fade;
        if (fade > 0.001) {
            let uv_b = in.rest_xz * (1.0 / 17.0);
            let deriv = textureSampleLevel(band_deriv, band_samp, uv_b, 2, 0.0);
            let disp = textureSampleLevel(band_disp, band_samp, uv_b, 2, 0.0);
            wave_elev += disp.y * scale_w;
            let k = fade * scale_w;
            d_dy_dx += deriv.x * k;
            d_dy_dz += deriv.y * k;
            d_dx_dx += deriv.z * k;
            d_dz_dz += deriv.w * k;
            d_dx_dz += disp.w * k;
            let ks = 0.3 * k;
            s_dy_dx += deriv.x * ks;
            s_dy_dz += deriv.y * ks;
            s_dx_dx += deriv.z * ks;
            s_dz_dz += deriv.w * ks;
            s_dx_dz += disp.w * ks;
        }
        roughness_sq += (1.0 - fade) * body.slope_var.z;
    }
    {
        let fade = 1.0 - smoothstep(0.25, 0.5, footprint * 4.0);
        band3_fade = fade;
        if (fade > 0.001) {
            let uv_b = in.rest_xz * (1.0 / 4.3);
            let deriv = textureSampleLevel(band_deriv, band_samp, uv_b, 3, 0.0);
            let disp = textureSampleLevel(band_disp, band_samp, uv_b, 3, 0.0);
            wave_elev += disp.y * scale_w;
            let k = fade * scale_w;
            d_dy_dx += deriv.x * k;
            d_dy_dz += deriv.y * k;
            d_dx_dx += deriv.z * k;
            d_dz_dz += deriv.w * k;
            d_dx_dz += disp.w * k;
        }
        roughness_sq += (1.0 - fade) * body.slope_var.w;
    }
    let roughness = clamp(sqrt(max(roughness_sq, 0.0004)), 0.02, 1.0);

    // Surface tangents from x + D: P(x) = (x + Dx, Dy, z + Dz). dDx/dz = dDz/dx for these waves.
    let tx = vec3f(1.0 + d_dx_dx, d_dy_dx, d_dx_dz);
    let tz = vec3f(d_dx_dz, d_dy_dz, 1.0 + d_dz_dz);
    let geom_n = normalize(cross(tz, tx));
    let n_dot_v = max(dot(geom_n, v), 1e-4);
    WATER_NORMAL = geom_n;
    WATER_NDOTV = n_dot_v;

    // Shared shadow term for reflection, scattering, caustics and foam (up-facing receiver).
    let sun_vis = sun_shadow(in.world, vec3f(0.0, 1.0, 0.0), view_depth);
    WATER_SUN_VIS = sun_vis;

    // ---- 2 & 3. Fresnel + reflection (sky, sun highlight, local lights).
    let f = water_fresnel(n_dot_v);
    WATER_FRESNEL = f;
    var r = reflect(-v, geom_n);
    if (r.y < 0.0) {
        r.y = -r.y;
    }
    r = normalize(r);
    let reflection = water_reflection(r, roughness, in.world);

    // ---- 4. Refraction: probe un-offset depth first, then refract the lookup. The offset uses a smooth
    // normal (bands 0 and 1, plus 30 percent of band 2) so short ripples do not tear the bed sample; the
    // unresolved slope variance blurs the sample instead.
    let raw_water_depth = in.pos.z;
    let view_cos = max(dot(view_ray, G.camera_fwd.xyz), 0.05);
    let exposure = max(G.exposure.x, 1e-6);
    let d0 = sample_depth_raw(uv0);
    let bed_z0 = select(1.0e9, G.camera_pos.w / max(d0, 1e-8), d0 > 0.0);
    let path0 = clamp((bed_z0 - view_depth) / view_cos, 0.0, 60.0);
    let depth0 = select(1.0e3, path0 * max(abs(view_ray.y), 1e-3), d0 > 0.0);
    let s_tx = vec3f(1.0 + s_dx_dx, s_dy_dx, s_dx_dz);
    let s_tz = vec3f(s_dx_dz, s_dy_dz, 1.0 + s_dz_dz);
    let smooth_n = normalize(cross(s_tz, s_tx));
    // Surface tilt (world horizontal normal) rather than the full view-space normal: flat still water makes
    // no offset at all (the still-water test requires the bed to stay in the same pixels).
    let tilt_xz = smooth_n.xz;
    // Sideways shift at the bed: at most 0.08 * depth metres, converted to pixels at the bed distance.
    let sm_max = 0.08 * depth0;
    var shift_xz = tilt_xz * sm_max;
    let sm_len = length(shift_xz);
    if (sm_len > sm_max && sm_len > 1e-8) {
        shift_xz = shift_xz * (sm_max / sm_len);
    }
    let shift_view = (G.view * vec4f(shift_xz.x, 0.0, shift_xz.y, 0.0)).xyz;
    let pixel_world_bed = max(bed_z0, 0.05) * 2.0 * tan_half_fov / max(G.render_size.y, 1.0);
    var off_px = vec2f(shift_view.x, -shift_view.y) / max(pixel_world_bed, 1e-5);
    let cap_px = 0.02 * max(G.render_size.y, 1.0);
    let off_px_len = length(off_px);
    if (off_px_len > cap_px) {
        off_px = off_px * (cap_px / off_px_len);
    }
    let off = off_px * G.render_size.zw;
    // Unresolved short-wave slope variance becomes a small blur of the refracted sample, growing with water
    // depth (at most 2 pixels radius, four taps) and none below 0.15 m.
    let residual_var = 0.49 * body.slope_var.z * band2_fade + body.slope_var.w * band3_fade;
    let blur_radius = clamp(0.7 * depth0 * sqrt(max(residual_var, 0.0)) / max(pixel_world_bed, 1e-5), 0.0, 2.0)
        * smoothstep(0.15, 0.30, depth0);
    let uv_off = clamp(uv0 + off, vec2f(0.001), vec2f(0.999));
    let d_off = sample_depth_raw(uv_off);
    // Reverse-Z: a larger depth at the offset is foreground in front of the water surface -> use un-offset.
    let use_off = d_off <= raw_water_depth;
    let sample_uv = select(uv0, uv_off, use_off);
    let d_raw = select(d0, d_off, use_off);
    let bed_z = select(1.0e9, G.camera_pos.w / max(d_raw, 1e-8), d_raw > 0.0);
    var path_d = clamp((bed_z - view_depth) / view_cos, 0.0, 60.0);
    if (d_raw <= 0.0) {
        path_d = 60.0;
    }
    path_d = max(path_d, 0.0);
    var scene_col_pre = vec3f(0.0);
    var bed_col = vec3f(0.0);
    if (d_raw > 0.0) {
        if (blur_radius > 0.25) {
            let step_uv = blur_radius * G.render_size.zw;
            let taps = array<vec2f, 4>(
                vec2f(step_uv.x, 0.0), vec2f(-step_uv.x, 0.0), vec2f(0.0, step_uv.y), vec2f(0.0, -step_uv.y));
            var acc = vec3f(0.0);
            var wsum = 0.0;
            for (var i = 0; i < 4; i = i + 1) {
                let tuv = clamp(sample_uv + taps[i], vec2f(0.001), vec2f(0.999));
                let td = sample_depth_raw(tuv);
                if (td > 0.0 && td <= raw_water_depth) {
                    acc += textureSampleLevel(scene_copy, lin_samp, tuv, 0.0).rgb;
                    wsum += 1.0;
                }
            }
            if (wsum > 0.0) {
                scene_col_pre = acc / wsum;
            } else {
                scene_col_pre = textureSampleLevel(scene_copy, lin_samp, sample_uv, 0.0).rgb;
            }
        } else {
            scene_col_pre = textureSampleLevel(scene_copy, lin_samp, sample_uv, 0.0).rgb;
        }
        bed_col = scene_col_pre / exposure;
    }

    // ---- 5. Absorption and scattering.
    let absorb = body.absorption.xyz;
    let trans = exp(-absorb * path_d);
    let atten = exp(-body.extinction.xyz * path_d);
    let light_reach = G.sun_illum.xyz * sun_vis + ambient_irradiance(vec3f(0.0, 1.0, 0.0));
    let scatter_col = body.scatter_ratio.xyz * (light_reach / PI);

    // ---- 6. Caustics on the bed (d < 8 m): a zero-mean pattern from the band-2 and band-3 derivative tiles at
    // the bed's world XZ shifted along the sun direction.
    var bed_rad = bed_col;
    if (path_d < 8.0 && scale_w > 0.0) {
        let bed_world = reconstruct_world(sample_uv, d_raw);
        let sun = G.sun_dir.xyz;
        let vertical = max(in.world.y - bed_world.y, 0.0);
        let entry_xz = bed_world.xz + sun.xz * (vertical / max(abs(sun.y), 0.25));
        let p2 = textureSampleLevel(band_deriv, band_samp, entry_xz / band_tile(2), 2, 0.0);
        let p3 = textureSampleLevel(band_deriv, band_samp, entry_xz / band_tile(3), 3, 0.0);
        let caustic = ((p2.z + p2.w) + 0.6 * (p3.z + p3.w)) * scale_w;
        let day = clamp(G.exposure.w, 0.0, 1.0);
        let fade = (1.0 - smoothstep(5.0, 8.0, path_d)) * day * sun_vis;
        bed_rad = bed_rad * (1.0 + caustic * 2.5 * fade);
    }
    let transmitted = max(bed_rad, vec3f(0.0)) * trans + scatter_col * (1.0 - atten);

    var color = reflection + (1.0 - f) * transmitted;

    // ---- 7. Foam: breaking crests (persistent history driven by the long-wave Jacobian) and a shore band
    // (vertical depth 0..0.35 m). Coverage is continuous 0..1 with cellular bubble modulation.
    // Without a bed depth (open sea to the horizon) treat the water as deep so the horizon never reads as shore.
    let water_depth = select(path_d * abs(view_ray.y), 1.0e3, d_raw <= 0.0);
    var noise = 0.5;
    let small_fade = 1.0 - smoothstep(0.015, 0.060, footprint);
    let large_fade = 1.0 - smoothstep(0.10, 0.35, footprint);
    let cell_s = foam_cell(in.rest_xz, 0.56);
    let cell_l = foam_cell(in.rest_xz, 4.8);
    let bubble = 0.55 * mix(0.5, cell_s, small_fade) + 0.45 * mix(0.5, cell_l, large_fade);
    let pattern = clamp(0.52 + 0.76 * bubble, 0.0, 1.0);
    let crest_gate = smoothstep(0.15, 0.50, scale_w);
    var hist = textureSampleLevel(foam_history, band_samp, in.rest_xz / 61.0, 0.0).r;
    if (footprint > 0.12 && hist > 0.003) {
        let o = (0.75 * footprint) / 61.0;
        let uv_h = in.rest_xz / 61.0;
        let h0 = hist;
        let h1 = textureSampleLevel(foam_history, band_samp, uv_h + vec2f(o, 0.0), 0.0).r;
        let h2 = textureSampleLevel(foam_history, band_samp, uv_h + vec2f(-o, 0.0), 0.0).r;
        let h3 = textureSampleLevel(foam_history, band_samp, uv_h + vec2f(0.0, o), 0.0).r;
        let h4 = textureSampleLevel(foam_history, band_samp, uv_h + vec2f(0.0, -o), 0.0).r;
        hist = 0.2 * (h0 + h1 + h2 + h3 + h4);
    }
    // Fade crest foam with view distance and break up the 61 m history tile with a low-frequency mask so the
    // distant ocean never shows a repeating grid of bright dots while close breaking crests stay vivid.
    let view_dist = length(G.camera_pos.xyz - in.world);
    let crest_fade = 1.0 - smoothstep(140.0, 420.0, view_dist);
    let breakup = 0.55 + 0.45 * foam_cell(in.rest_xz * 0.13 + vec2f(17.3, 41.7), 61.0);
    let crest = clamp(hist * pattern * crest_gate * crest_fade * breakup, 0.0, 1.0);

    var shore = 0.0;
    if (water_depth > 0.0 && water_depth < 0.35 && d_raw > 0.0) {
        let bed0 = reconstruct_world(uv0, d0);
        let shore_depth0 = max(in.world.y - bed0.y, 0.0);
        let sx = vec2f(max(G.render_size.z, 1e-4), 0.0);
        let sy = vec2f(0.0, max(G.render_size.w, 1e-4));
        let dx_uv = clamp(uv0 + sx, vec2f(0.001), vec2f(0.999));
        let dy_uv = clamp(uv0 + sy, vec2f(0.001), vec2f(0.999));
        let dx_raw = sample_depth_raw(dx_uv);
        let dy_raw = sample_depth_raw(dy_uv);
        var to_shore = vec2f(0.0);
        if (dx_raw > 0.0 && dy_raw > 0.0) {
            let bx = reconstruct_world(dx_uv, dx_raw);
            let by = reconstruct_world(dy_uv, dy_raw);
            let depth_x = max(in.world.y - bx.y, 0.0);
            let depth_y = max(in.world.y - by.y, 0.0);
            let ax = bx.xz - bed0.xz;
            let ay = by.xz - bed0.xz;
            let det = ax.x * ay.y - ax.y * ay.x;
            if (abs(det) > 1.0e-8) {
                let gx = ((depth_x - shore_depth0) * ay.y - (depth_y - shore_depth0) * ay.x) / det;
                let gz = (ax.x * (depth_y - shore_depth0) - ax.y * (depth_x - shore_depth0)) / det;
                let g = vec2f(gx, gz);
                let gl = length(g);
                if (gl > 1.0e-6) {
                    to_shore = -g / gl;
                }
            }
        }
        // The pattern is anchored to the surface's rest position (moves with the waves) and translated
        // toward the shore over time, biased by the local wave height.
        let base = in.rest_xz - to_shore * (G.time.x * 0.30) + vec2f(wave_elev * 0.35, -wave_elev * 0.20);
        let lace = shore_lace(base);
        noise = lace;
        let wave_up = max(wave_elev, 0.0);
        // Width grows with the local wave height; flat water (wave_scale 0) keeps only the thin waterline line.
        let width = clamp(0.025 + 0.11 * scale_w + 0.95 * wave_up, 0.025, 0.35);
        let env = 1.0 - smoothstep(0.0, width, water_depth);
        // Finite-difference slope of the lace field so the foam edge falls over at least 4 cm on the surface
        // close up and at least 1.5 screen pixels at any distance.
        let e = max(0.015, 0.5 * footprint);
        let lx = shore_lace(base + vec2f(e, 0.0));
        let lz = shore_lace(base + vec2f(0.0, e));
        let grad = length(vec2f(lx - lace, lz - lace)) / e;
        let span_m = max(0.04, 1.5 * footprint);
        let hw = max(0.5 * span_m * grad / 0.61, 0.01);
        let thr = 0.58 - 0.28 * env;
        let band = smoothstep(thr - hw, thr + hw, lace) * smoothstep(0.0, 0.12, env);
        let line = 1.0 - smoothstep(0.004, 0.026 + 0.012 * wave_up, water_depth);
        let line_mask = smoothstep(0.22, 0.50, line * (0.55 + 0.75 * lace));
        shore = clamp(max(line_mask, band) * pattern, 0.0, 1.0);
    }
    let foam = clamp(max(crest, shore), 0.0, 1.0);

    if (body.absorption.w > 0.5) {
        var dbg: FsOut;
        if (body.absorption.w > 3.5) {
            // Debug mode 4: refraction offset in pixels, normalised by the 2 percent screen-height cap.
            dbg.color = vec4f(0.5 + 0.5 * off_px.x / cap_px, 0.5 + 0.5 * off_px.y / cap_px, 0.25, 1.0);
        } else if (body.absorption.w > 2.5) {
            // Debug mode 3: red = 0.69 * foam, green = 0.69 * sqrt(vertical depth / 4 m), blue marker. Values
            // are offset by +0.09 so the Neutral display transform stays linear (no toe, no highlight roll-off).
            let depth_code = sqrt(clamp(water_depth / 4.0, 0.0, 1.0));
            dbg.color = vec4f(0.09 + 0.69 * foam, 0.09 + 0.69 * depth_code, 0.54, 1.0);
        } else if (body.absorption.w > 1.5) {
            dbg.color = vec4f(path_d / 10.0, shore, noise, 1.0);
        } else {
            // Debug mode 1: red channel = visible foam (mask times soft-edge fade) on water fragments.
            dbg.color = vec4f(foam * smoothstep(0.0, 0.03, path_d), 0.0, 0.0, 1.0);
        }
        dbg.velocity = in.velocity;
        return dbg;
    }

    if (foam > 0.001) {
        // Bubble relief: perturb the foam normal from the cellular field gradient (faded with distance).
        let e_f = max(0.012, 0.5 * footprint);
        let h_off_x = 0.55 * mix(0.5, foam_cell(in.rest_xz + vec2f(e_f, 0.0), 0.56), small_fade)
            + 0.45 * mix(0.5, foam_cell(in.rest_xz + vec2f(e_f, 0.0), 4.8), large_fade);
        let h_off_z = 0.55 * mix(0.5, foam_cell(in.rest_xz + vec2f(0.0, e_f), 0.56), small_fade)
            + 0.45 * mix(0.5, foam_cell(in.rest_xz + vec2f(0.0, e_f), 4.8), large_fade);
        let h_base = 0.55 * mix(0.5, cell_s, small_fade) + 0.45 * mix(0.5, cell_l, large_fade);
        let bump = vec2f(h_off_x - h_base, h_off_z - h_base) / e_f * (0.010 * large_fade);
        let foam_n = normalize(vec3f(geom_n.x - bump.x, geom_n.y, geom_n.z - bump.y));
        // Foam albedo: 0.75 where coverage is 1, falling to 0.5 at coverage 0.3.
        let foam_albedo = mix(0.5, 0.75, clamp((foam - 0.3) / 0.7, 0.0, 1.0));
        let fs = make_surface(vec3f(foam_albedo), 0.7, 0.0, 1.0, foam_n, max(dot(foam_n, v), 1e-3));
        let foam_direct = brdf_cos(foam_n, v, G.sun_dir.xyz, fs) * G.sun_illum.xyz * sun_vis;
        let foam_ambient = ambient_light(foam_n, v, fs, 1.0);
        // Foam is a rough white diffuse surface lit by the sun and ambient. The night exposure lifts moonlit
        // surfaces far above the 5 percent daylight limit the wave-4 spec sets for foam, so its sun/ambient
        // response is damped at night.
        let day = clamp(G.exposure.w, 0.0, 1.0);
        let night_dim = 0.05 + 0.95 * day;
        let foam_col = max((foam_direct + foam_ambient) * night_dim, vec3f(0.0));
        // Foam-covered pixels go dark at night as the spec requires (the night exposure lifts moonlit water
        // reflections too high for the foam night test), while daytime mixing leaves water show-through intact.
        color = mix(color * night_dim, foam_col, foam);
    }

    // ---- 8. Soft edge over the first 3 cm of depth, then ---- 9. pre-exposure, velocity.
    let alpha = smoothstep(0.0, 0.03, path_d);
    var hdr = sanitize(color) * G.exposure.x;
    if (alpha < 0.999) {
        hdr = mix(max(scene_col_pre, vec3f(0.0)), hdr, alpha);
        hdr = sanitize(hdr);
    }

    var o: FsOut;
    o.color = vec4f(hdr, 1.0);
    o.velocity = in.velocity;
    return o;
}
