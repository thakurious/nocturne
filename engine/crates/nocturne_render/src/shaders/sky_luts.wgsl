// sky_luts.wgsl: compute shaders that build the atmosphere LUTs (Hillaire 2020 / EGSR, see sky_common.wgsl).
// OWNER: atmosphere engineer. Fully private: @group(0) here is SkyPass's own compute bind group, NOT the
// frozen frame/lighting/material groups (this file is never included by forward.wgsl or any shared pass).
//
// Four entry points selected by `#define KERNEL_*` (one active per compiled variant, see shader::VARIANTS):
// each kernel's bindings are guarded by its own #ifdef so the single preprocessed module only ever declares
// ONE set of @group(0) bindings (naga compiles the whole file as one module regardless of which function a
// pipeline picks as its entry point, so distinct kernels cannot share binding slots with different types).
//   cs_transmittance : 256x64, built once at startup (desert atmosphere constants never change at runtime).
//   cs_multiscatter  : 32x32, built once at startup, right after transmittance.
//   cs_skyview       : 192x108, rebuilt every frame (direction/camera-height dependent); same pipeline is
//                      dispatched twice (sun -> lut_a, moon -> lut_b, the latter skipped when the moon
//                      contributes nothing) with a different FrameUniform.
//   cs_aerial        : 32x32x32, rebuilt every frame.
#include "sky_common.wgsl"

fn safe_integral(s: vec3f, sigma_t: vec3f, dt: f32, ext: vec3f) -> vec3f {
    let denom = max(sigma_t, vec3f(1e-8));
    let naive = s * dt;
    let analytic = (s - s * ext) / denom;
    return select(naive, analytic, sigma_t > vec3f(1e-8));
}

#ifdef KERNEL_TRANSMITTANCE

@group(0) @binding(0) var transmittance_out: texture_storage_2d<rgba16float, write>;

// Beer-Lambert optical depth by midpoint-rule quadrature along the ray to the top of the atmosphere.
fn integrate_transmittance(r_km: f32, mu: f32, steps: u32) -> vec3f {
    let d = distance_to_top(r_km, mu);
    if (d <= 0.0) { return vec3f(1.0); }
    let dt = d / f32(steps);
    var tau = vec3f(0.0);
    for (var i: u32 = 0u; i < steps; i = i + 1u) {
        let t = (f32(i) + 0.5) * dt;
        let r_t = sqrt(max(r_km * r_km + t * t + 2.0 * r_km * t * mu, 0.0));
        let h_km = max(r_t - R_GROUND_KM, 0.0);
        tau = tau + extinction(h_km) * dt;
    }
    return exp(-tau);
}

@compute @workgroup_size(8, 8, 1)
fn cs_transmittance(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u32(TRANSMITTANCE_W) || gid.y >= u32(TRANSMITTANCE_H)) { return; }
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(TRANSMITTANCE_W, TRANSMITTANCE_H);
    let sub = vec2f(from_subuv(uv.x, TRANSMITTANCE_W), from_subuv(uv.y, TRANSMITTANCE_H));
    let rmu = transmittance_subuv_to_rmu(sub);
    let t = integrate_transmittance(rmu.x, rmu.y, 40u);
    textureStore(transmittance_out, vec2i(gid.xy), vec4f(t, 1.0));
}

#endif // KERNEL_TRANSMITTANCE

#ifdef KERNEL_MULTISCATTER

@group(0) @binding(0) var ms_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(1) var ms_transmittance: texture_2d<f32>;
@group(0) @binding(2) var ms_samp: sampler;

var<workgroup> ms_l: array<vec3f, 64>;
var<workgroup> ms_as1: array<vec3f, 64>;

fn sample_transmittance_to_top(r_km: f32, mu: f32) -> vec3f {
    let sub = transmittance_rmu_to_subuv(r_km, mu);
    let uv = vec2f(to_subuv(clamp(sub.x, 0.0, 1.0), TRANSMITTANCE_W), to_subuv(clamp(sub.y, 0.0, 1.0), TRANSMITTANCE_H));
    return textureSampleLevel(ms_transmittance, ms_samp, uv, 0.0).rgb;
}

// One 64-direction stratified-sphere second-order-scattering estimate per output texel (3.1.3 Multi-scattering
// LUT). `@workgroup_size(1,1,64)`: thread index = direction index (8x8 stratified).
@compute @workgroup_size(1, 1, 64)
fn cs_multiscatter(@builtin(workgroup_id) wid: vec3u, @builtin(local_invocation_index) tid: u32) {
    let uv = (vec2f(wid.xy) + 0.5) / vec2f(MULTISCATTER_N);
    let rmu = multiscatter_uv_to_rmu(uv);
    let r_km = rmu.x;
    let sun_mu = rmu.y;

    let i = tid / 8u;
    let j = tid % 8u;
    let theta = 2.0 * PI * (f32(i) + 0.5) / 8.0;
    let phi = acos(1.0 - 2.0 * (f32(j) + 0.5) / 8.0);
    let dir = vec3f(sin(phi) * cos(theta), cos(phi), sin(phi) * sin(theta));
    let view_mu = dir.y;
    let cos_view_sun = clamp(view_mu * sun_mu + sqrt(max(1.0 - view_mu * view_mu, 0.0)) * sqrt(max(1.0 - sun_mu * sun_mu, 0.0)), -1.0, 1.0);

    let steps = 20u;
    let d_top = distance_to_top(r_km, view_mu);
    let d_ground = distance_to_ground(r_km, view_mu);
    var d = d_top;
    var hit_ground = false;
    if (d_ground >= 0.0) { d = d_ground; hit_ground = true; }

    var throughput = vec3f(1.0);
    var l = vec3f(0.0);       // second-order scattered radiance for a unit sun
    var as1 = vec3f(0.0);     // transfer factor: integral of sigma_s * throughput (isotropic phase 1/4pi folded in)
    if (d > 0.0) {
        let dt = d / f32(steps);
        for (var s: u32 = 0u; s < steps; s = s + 1u) {
            let t = (f32(s) + 0.5) * dt;
            let r_t = sqrt(max(r_km * r_km + t * t + 2.0 * r_km * t * view_mu, 0.0));
            let h_km = max(r_t - R_GROUND_KM, 0.0);
            let sigma_t = extinction(h_km);
            let sigma_s = scattering_rayleigh(h_km) + vec3f(scattering_mie(h_km));
            let sun_ground = distance_to_ground(r_t, sun_mu);
            var t_sun = vec3f(0.0);
            if (sun_ground < 0.0) { t_sun = sample_transmittance_to_top(r_t, sun_mu); }
            let ext = exp(-sigma_t * dt);
            // Isotropic phase (1 / 4pi) for the second-order estimate (3.1.3).
            let s_l = t_sun * sigma_s * (1.0 / (4.0 * PI));
            let s_as1 = sigma_s * (1.0 / (4.0 * PI));
            l = l + throughput * safe_integral(s_l, sigma_t, dt, ext);
            as1 = as1 + throughput * safe_integral(s_as1, sigma_t, dt, ext);
            throughput = throughput * ext;
        }
        if (hit_ground) {
            let sun_ground_final = distance_to_ground(R_GROUND_KM, sun_mu);
            var t_sun_g = vec3f(0.0);
            if (sun_ground_final < 0.0) { t_sun_g = sample_transmittance_to_top(R_GROUND_KM, sun_mu); }
            l = l + throughput * t_sun_g * (max(sun_mu, 0.0) * GROUND_ALBEDO / PI);
        }
    }
    ms_l[tid] = l;
    ms_as1[tid] = as1;
    workgroupBarrier();
    if (tid == 0u) {
        var sum_l = vec3f(0.0);
        var sum_as1 = vec3f(0.0);
        for (var k: u32 = 0u; k < 64u; k = k + 1u) {
            sum_l = sum_l + ms_l[k];
            sum_as1 = sum_as1 + ms_as1[k];
        }
        // Each direction carried weight 4pi/64 (uniform stratified sphere sampling); fold that in now.
        let w = 4.0 * PI / 64.0;
        // Second-order radiance is light gathered from the whole sphere and scattered ONCE MORE toward the viewer,
        // so it takes the isotropic phase 1/(4pi) a second time: (sum * 4pi/64) / (4pi) = the plain average.
        // Until 15 Dec 2026 this line was `sum_l * w`, which made multiple scattering 4pi (12.6x) too strong and
        // the whole sky two to three times too bright (measured with examples/sky_measure.rs).
        let l2 = sum_l / 64.0;
        let f_ms = sum_as1 * w;
        let one_minus_f = max(vec3f(1.0) - f_ms, vec3f(0.01));
        let psi_ms = (l2 / one_minus_f) * MULTI_SCATTER_FACTOR;
        textureStore(ms_out, vec2i(wid.xy), vec4f(psi_ms, 1.0));
    }
}

#endif // KERNEL_MULTISCATTER

#ifdef KERNEL_SKYVIEW

struct SkyViewUniform {
    light_dir: vec4f,   // xyz towards the body (sun or moon), w = r_km (camera height, planet-relative)
    params: vec4f,      // x unused, y unused, z unused, w unused
}

@group(0) @binding(0) var sv_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(1) var sv_transmittance: texture_2d<f32>;
@group(0) @binding(2) var sv_multiscatter: texture_2d<f32>;
@group(0) @binding(3) var sv_samp: sampler;
@group(0) @binding(4) var<uniform> sv: SkyViewUniform;

const SKYVIEW_W: f32 = 192.0;
const SKYVIEW_H: f32 = 108.0;

fn sample_multiscatter(r_km: f32, mu_sun: f32) -> vec3f {
    let u = 0.5 + 0.5 * mu_sun;
    let v = clamp((r_km - R_GROUND_KM) / (R_TOP_KM - R_GROUND_KM), 0.0, 1.0);
    let uv = vec2f(to_subuv(u, MULTISCATTER_N), to_subuv(v, MULTISCATTER_N));
    return textureSampleLevel(sv_multiscatter, sv_samp, uv, 0.0).rgb;
}
fn sample_transmittance_sv(r_km: f32, mu: f32) -> vec3f {
    let sub = transmittance_rmu_to_subuv(r_km, mu);
    let uv = vec2f(to_subuv(clamp(sub.x, 0.0, 1.0), TRANSMITTANCE_W), to_subuv(clamp(sub.y, 0.0, 1.0), TRANSMITTANCE_H));
    return textureSampleLevel(sv_transmittance, sv_samp, uv, 0.0).rgb;
}

// Decode a sky-view texel (quadratic horizon-focused latitude mapping, 3.1.3) to a view direction in a frame
// where +Y is "up" (away from the planet centre) and +Z is "towards the sun's azimuth".
fn skyview_decode(uv_in: vec2f, r_km: f32) -> vec3f {
    let uv = vec2f(from_subuv(uv_in.x, SKYVIEW_W), from_subuv(uv_in.y, SKYVIEW_H));
    let v_horizon = sqrt(max(r_km * r_km - R_GROUND_KM * R_GROUND_KM, 0.0));
    let beta = acos(clamp(v_horizon / r_km, -1.0, 1.0));
    let zenith_horizon_angle = PI - beta;
    var cos_zenith: f32;
    if (uv.y < 0.5) {
        var c = 1.0 - 2.0 * uv.y;
        c = 1.0 - c * c;
        cos_zenith = cos(zenith_horizon_angle * c);
    } else {
        let c = pow(2.0 * uv.y - 1.0, 2.0);
        cos_zenith = cos(zenith_horizon_angle + beta * c);
    }
    let cx = uv.x * uv.x;
    let light_view_cos = -(2.0 * cx - 1.0);
    let sin_zenith = sqrt(max(1.0 - cos_zenith * cos_zenith, 0.0));
    let az = acos(clamp(light_view_cos, -1.0, 1.0));
    return vec3f(sin_zenith * sin(az), cos_zenith, sin_zenith * cos(az));
}

@compute @workgroup_size(8, 8, 1)
fn cs_skyview(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u32(SKYVIEW_W) || gid.y >= u32(SKYVIEW_H)) { return; }
    let r_km = sv.light_dir.w;
    let sun_mu = clamp(sv.light_dir.y, -1.0, 1.0);
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(SKYVIEW_W, SKYVIEW_H);
    let dir = skyview_decode(uv, r_km);
    let view_mu = clamp(dir.y, -1.0, 1.0);
    let cos_view_sun = clamp(dir.z * sqrt(max(1.0 - sun_mu * sun_mu, 0.0)) + dir.y * sun_mu, -1.0, 1.0);

    // Deliberately ignore the idealised-planet ground intersection here (unlike the multi-scatter LUT, which
    // needs it for a correct second-order estimate): `fs_sky` only ever draws pixels where depth == 0, i.e.
    // no real geometry was hit, so this LUT is never actually showing "the ground" -- the basin's real
    // terrain is finite (a 512 m bowl, not an infinite plane), so a downward-pitched ray from an elevated
    // camera can clear the terrain's silhouette while still pointing below LOCAL level. Truncating the march
    // at the idealised sphere's surface there hits it after only a kilometre or two (pure trigonometry: at a
    // few hundred metres of altitude, a couple of degrees below level reaches "ground" within a few km), far
    // short of the ~8 km Rayleigh scale height, so the accumulated in-scatter was a dim, flat, wrong-looking
    // patch instead of a continuation of the hazy sky gradient. Marching the full column to space instead
    // gives a smooth, physically-reasonable-looking result for this (otherwise undefined) view direction.
    let d = distance_to_top(r_km, view_mu);

    var l = vec3f(0.0);
    if (d > 0.0) {
        let steps = 30u;
        var throughput = vec3f(1.0);
        for (var s: u32 = 0u; s < steps; s = s + 1u) {
            // t^2-like sample distribution packs samples near the camera (3.1.3).
            let t0 = d * pow(f32(s) / f32(steps), 2.0);
            let t1 = d * pow(f32(s + 1u) / f32(steps), 2.0);
            let t = t0 + 0.3 * (t1 - t0);
            let dt = max(t1 - t0, 1e-5);
            let r_t = sqrt(max(r_km * r_km + t * t + 2.0 * r_km * t * view_mu, 0.0));
            let h_km = max(r_t - R_GROUND_KM, 0.0);
            let sigma_t = extinction(h_km);
            let ray_s = scattering_rayleigh(h_km);
            let mie_s = scattering_mie(h_km);
            let sun_ground = distance_to_ground(r_t, sun_mu);
            var t_sun = vec3f(0.0);
            if (sun_ground < 0.0) { t_sun = sample_transmittance_sv(r_t, sun_mu); }
            let psi_ms = sample_multiscatter(r_t, sun_mu);
            let phase = ray_s * rayleigh_phase(cos_view_sun) + vec3f(mie_s * mie_phase(MIE_G, cos_view_sun));
            let s_rad = t_sun * phase + psi_ms * (ray_s + vec3f(mie_s));
            let ext = exp(-sigma_t * dt);
            l = l + throughput * safe_integral(s_rad, sigma_t, dt, ext);
            throughput = throughput * ext;
        }
        // NOTE (deliberate, unlike the multi-scatter LUT above): no ground-albedo bounce add here. This LUT
        // is only ever sampled for genuinely visible SKY pixels (`fs_sky` only runs where depth == 0, i.e. no
        // real geometry was hit) or for ambient/specular lookups that already have their own explicit ground
        // bounce term (ambient.wgsl). Marching to the idealised smooth-planet "ground" for a steeply downward
        // ray from an elevated camera (common from `overlook`/`aerial`-style views looking past the mesa rim)
        // hits that ground almost immediately with little attenuation, so adding a flat albedo term here
        // produced a bright, flat, desaturated patch at the horizon instead of a fading haze (see the final
        // report). Simply stopping the march's accumulated in-scatter at the ground distance is correct.
    }
    textureStore(sv_out, vec2i(gid.xy), vec4f(max(l, vec3f(0.0)), 1.0));
}

#endif // KERNEL_SKYVIEW

#ifdef KERNEL_AERIAL

struct AerialUniform {
    inv_view_proj: mat4x4f,
    camera_pos_r: vec4f, // xyz world camera pos (m), w = r_km
    light_dir_e: vec4f,  // xyz towards the sun, w = top-of-atmosphere illuminance (klx, unit-sun LUT so unused here)
    params: vec4f,       // x Dmax_km, y slice_count, z unused, w unused
}

@group(0) @binding(0) var ap_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(1) var ap_transmittance: texture_2d<f32>;
@group(0) @binding(2) var ap_multiscatter: texture_2d<f32>;
@group(0) @binding(3) var ap_samp: sampler;
@group(0) @binding(4) var<uniform> ap: AerialUniform;

const AERIAL_N: f32 = 32.0;

fn sample_transmittance_ap(r_km: f32, mu: f32) -> vec3f {
    let sub = transmittance_rmu_to_subuv(r_km, mu);
    let uv = vec2f(to_subuv(clamp(sub.x, 0.0, 1.0), TRANSMITTANCE_W), to_subuv(clamp(sub.y, 0.0, 1.0), TRANSMITTANCE_H));
    return textureSampleLevel(ap_transmittance, ap_samp, uv, 0.0).rgb;
}
fn sample_multiscatter_ap(r_km: f32, mu_sun: f32) -> vec3f {
    let u = 0.5 + 0.5 * mu_sun;
    let v = clamp((r_km - R_GROUND_KM) / (R_TOP_KM - R_GROUND_KM), 0.0, 1.0);
    let uv = vec2f(to_subuv(u, MULTISCATTER_N), to_subuv(v, MULTISCATTER_N));
    return textureSampleLevel(ap_multiscatter, ap_samp, uv, 0.0).rgb;
}

@compute @workgroup_size(8, 8, 1)
fn cs_aerial(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u32(AERIAL_N) || gid.y >= u32(AERIAL_N)) { return; }
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(AERIAL_N);
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let far_h = ap.inv_view_proj * vec4f(ndc, 1.0, 1.0);
    let far_pt = far_h.xyz / far_h.w;
    let cam = ap.camera_pos_r.xyz;
    let dir = normalize(far_pt - cam);
    let r_km = ap.camera_pos_r.w;
    let view_mu = clamp(dir.y, -1.0, 1.0);
    let sun_mu = clamp(ap.light_dir_e.y, -1.0, 1.0);
    let cos_view_sun = clamp(dot(dir, ap.light_dir_e.xyz), -1.0, 1.0);

    let d_max_km = ap.params.x;
    let slices = u32(ap.params.y);
    var throughput = vec3f(1.0);
    var l = vec3f(0.0);
    var prev_t_km = 0.0;
    for (var k: u32 = 0u; k < slices; k = k + 1u) {
        let slice_t_km = d_max_km * pow((f32(k) + 1.0) / f32(slices), 2.0);
        let seg_km = max(slice_t_km - prev_t_km, 1e-6);
        let sub = 2u;
        let sub_dt = seg_km / f32(sub);
        for (var ss: u32 = 0u; ss < sub; ss = ss + 1u) {
            let t_km = prev_t_km + (f32(ss) + 0.5) * sub_dt;
            let r_t = sqrt(max(r_km * r_km + t_km * t_km + 2.0 * r_km * t_km * view_mu, 0.0));
            let h_km = max(r_t - R_GROUND_KM, 0.0);
            let sigma_t = extinction(h_km);
            let ray_s = scattering_rayleigh(h_km);
            let mie_s = scattering_mie(h_km);
            let sun_ground = distance_to_ground(r_t, sun_mu);
            var t_sun = vec3f(0.0);
            if (sun_ground < 0.0) { t_sun = sample_transmittance_ap(r_t, sun_mu); }
            let psi_ms = sample_multiscatter_ap(r_t, sun_mu);
            let phase = ray_s * rayleigh_phase(cos_view_sun) + vec3f(mie_s * mie_phase(MIE_G, cos_view_sun));
            let s_rad = t_sun * phase + psi_ms * (ray_s + vec3f(mie_s));
            let ext = exp(-sigma_t * sub_dt);
            l = l + throughput * safe_integral(s_rad, sigma_t, sub_dt, ext);
            throughput = throughput * ext;
        }
        prev_t_km = slice_t_km;
        // Fade the very first slice in from zero to avoid a visible shell at the camera (3.1.3).
        let fade = clamp(f32(k) * 2.0 / max(f32(slices), 1.0), 0.0, 1.0);
        let mean_t = (throughput.x + throughput.y + throughput.z) / 3.0;
        textureStore(ap_out, vec3i(vec2i(gid.xy), i32(k)), vec4f(l * fade, clamp(1.0 - mean_t, 0.0, 1.0)));
    }
}

#endif // KERNEL_AERIAL
