// sky_model.wgsl: the sky's visible appearance, built from SkyPass's physically-based LUTs.
// OWNER: atmosphere engineer. Keep the two frozen signatures (`sky_radiance`, `sun_disc`); everything else here
// is a private helper. IMPORTANT: this file is `#include`d by BOTH `ambient.wgsl` (inside forward.wgsl's
// pipeline: groups 0/1/2 only) and `sky.wgsl` (groups 0/1/3). Every function here must therefore use ONLY
// group 0 (`G`) and group 1 (`sky_lut_ab`, `lin_samp`) resources -- never a private group 3
// binding (the LUT build itself, which DOES need group-3-only transmittance/multi-scatter textures, lives in
// `sky_luts.wgsl` / `passes/sky.rs` instead). Values returned are scene-linear, NOT pre-exposed (the caller
// multiplies the final sum by `G.exposure.x` once, per docs/WAVE2.md section 4).
//
// `sky_lut_ab` layer 0 = sky-view LUT for the sun (built for a unit sun; scaled here by `G.celestial_sun.w`,
// the real top-of-atmosphere illuminance, klx -- so scrubbing time of day never rebuilds the expensive LUTs).
// `sky_lut_b` = sky-view LUT for the moon (unit source; scaled by `G.moon_color.xyz`, already the real
// ground-referenced moonlight colour the lighting owner tuned, so the moon stays the stylised cool tint).
#include "lighting_bindings.wgsl"

const SKY_R_GROUND_KM: f32 = 6360.0;
const SKY_R_TOP_KM: f32 = 6460.0;
const SKYVIEW_W: f32 = 192.0;   // MUST match passes/sky.rs::SKYVIEW_SIZE
const SKYVIEW_H: f32 = 108.0;

fn sky_to_subuv(u: f32, n: f32) -> f32 { return (u * (n - 1.0) + 0.5) / n; }

fn camera_r_km() -> f32 {
    return SKY_R_GROUND_KM + max(G.camera_pos.y, 0.0) / 1000.0;
}

// Encode a world direction (unit, +Y up) into sky-view LUT uv for a camera at radius `r_km`, given the
// direction towards the light this LUT's azimuth frame is built around (3.1.3 "Encode").
fn skyview_encode(dir: vec3f, light_dir: vec3f, r_km: f32) -> vec2f {
    let v_horizon = sqrt(max(r_km * r_km - SKY_R_GROUND_KM * SKY_R_GROUND_KM, 0.0));
    let beta = acos(clamp(v_horizon / r_km, -1.0, 1.0));
    let zenith_horizon_angle = PI - beta;
    let cos_zenith = clamp(dir.y, -1.0, 1.0);
    let zenith_angle = acos(cos_zenith);
    var uv_y: f32;
    if (zenith_angle < zenith_horizon_angle) {
        var c = 1.0 - zenith_angle / max(zenith_horizon_angle, 1e-5);
        c = sqrt(clamp(c, 0.0, 1.0));
        c = 1.0 - c;
        uv_y = 0.5 * c;
    } else {
        let c = sqrt(clamp((zenith_angle - zenith_horizon_angle) / max(beta, 1e-5), 0.0, 1.0));
        uv_y = 0.5 * c + 0.5;
    }
    let view_h = dir - vec3f(0.0, dir.y, 0.0);
    let light_h = light_dir - vec3f(0.0, light_dir.y, 0.0);
    let lv = length(view_h);
    let lh = length(light_h);
    var light_view_cos = 1.0;
    if (lv > 1e-4 && lh > 1e-4) {
        light_view_cos = clamp(dot(view_h, light_h) / (lv * lh), -1.0, 1.0);
    }
    let uv_x = sqrt(clamp(0.5 - 0.5 * light_view_cos, 0.0, 1.0));
    return vec2f(sky_to_subuv(uv_x, SKYVIEW_W), sky_to_subuv(uv_y, SKYVIEW_H));
}

fn sample_sky_view(tex: texture_2d_array<f32>, layer: i32, dir: vec3f, light_dir: vec3f) -> vec3f {
    let r_km = camera_r_km();
    let uv = skyview_encode(dir, light_dir, r_km);
    return textureSampleLevel(tex, lin_samp, uv, layer, 0.0).rgb;
}

// In-scattered sky radiance WITHOUT the sun/moon disc (safe to use for both the visible sky and ambient).
fn sky_radiance(dir: vec3f) -> vec3f {
    // The LUT's multiple-scattering approximation keeps a little light alive long after sunset, which showed up as
    // a pink band on the horizon at midnight. Real twilight is over once the sun is 18 degrees down.
    let twilight = smoothstep(-0.31, -0.10, G.celestial_sun.y);
    let sun_part = sample_sky_view(sky_lut_ab, 0, dir, G.celestial_sun.xyz) * G.celestial_sun.w * twilight;
    let moon_part = sample_sky_view(sky_lut_ab, 1, dir, G.celestial_moon.xyz) * G.moon_color.xyz;
    return max(sun_part + moon_part, vec3f(0.0));
}

// Cheap hemisphere irradiance estimate for the `ambient_light` hook (brief 3.1.5 point 3, "or equivalent" --
// a 9-direction cosine-weighted fan around `n` sampling the real sky-view LUTs, instead of a full per-frame SH
// solve: ambient.wgsl has no spare binding to carry SH coefficients out of a compute pass, see the final report).
fn sky_hemisphere_irradiance(n: vec3f) -> vec3f {
    // Build an orthonormal basis around n.
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(n.y) > 0.99);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    var irr = sky_radiance(n) * 0.28; // pole sample, largest solid angle weight
    let ring_elev = 0.6; // ~37 deg off n: cos-weighted ring captures most of the hemisphere's irradiance
    let ring_h = sqrt(max(1.0 - ring_elev * ring_elev, 0.0));
    for (var i = 0; i < 8; i = i + 1) {
        let a = f32(i) * (2.0 * PI / 8.0);
        let dir = normalize(n * ring_elev + (t * cos(a) + b * sin(a)) * ring_h);
        irr += sky_radiance(dir) * (0.72 / 8.0);
    }
    return irr * PI; // convert the (roughly cosine-weighted) average radiance sample to irradiance
}

// ---------------------------------------------------------------- sun / moon disc (closed-form, no LUT)
//
// The disc is evaluated with a cheap closed-form Kasten-Young air-mass transmittance (the SAME model
// `lighting.rs` uses for `Environment::sun_illuminance`/`key_illuminance`, duplicated by hand here since this
// file cannot see lighting's private constants) rather than the sky-view LUT: it keeps the point-sampled disc
// colour consistent with what forward-shaded surfaces receive as direct sunlight, and avoids needing a group-3
// transmittance-texture binding in a file shared with `ambient.wgsl` (see the file header).
const DISC_TAU_RAYLEIGH: vec3f = vec3f(0.0464, 0.1085, 0.2648);
const DISC_TAU_OZONE: vec3f = vec3f(0.0098, 0.0282, 0.0013);
const DISC_TAU_MIE: f32 = 0.055;

fn disc_air_mass(elev_rad: f32) -> f32 {
    let e_deg = degrees(max(elev_rad, -0.0175));
    let s = max(sin(elev_rad), -0.0175);
    return 1.0 / (s + 0.50572 * pow(e_deg + 6.07995, -1.6364));
}
fn disc_transmittance(elev_rad: f32) -> vec3f {
    let m = disc_air_mass(elev_rad);
    return exp(-(DISC_TAU_RAYLEIGH + DISC_TAU_OZONE + vec3f(DISC_TAU_MIE)) * m);
}

// Neckel-form limb darkening (3.1.4): `a` is per-channel (680/550/440 nm), normalised so the disc still
// integrates to the authored illuminance (`2/(a+2)` mean factor).
const LIMB_A: vec3f = vec3f(0.397, 0.503, 0.652);
const LIMB_MEAN: vec3f = vec3f(0.83706, 0.79814, 0.75439); // 2/(a+2)

fn limb_darkening(r01: f32) -> vec3f {
    let mu = sqrt(max(1.0 - r01 * r01, 0.0));
    let f = vec3f(1.0) - LIMB_A * (vec3f(1.0) - vec3f(pow(mu, LIMB_A.x), pow(mu, LIMB_A.y), pow(mu, LIMB_A.z)));
    return f / LIMB_MEAN;
}

// Soft highlight compression so the disc can never overflow the fp16 HDR target or blow out TAA/bloom
// neighbourhood clamps (3.1.4 pitfall); `cap` is in the same un-pre-exposed klx/knit-ish units as the rest of
// the sky.
fn soft_cap(l: vec3f, cap: f32) -> vec3f {
    return cap * (vec3f(1.0) - exp(-l / cap));
}

// Angular radius used for the RENDERED disc (slightly enlarged vs the physical 0.2725 deg for readability at
// 1920x1200; the radiance normalisation below keeps it from reading as oversized/blown out).
const SUN_DISC_ANGULAR_RADIUS: f32 = 0.33 * 0.0174533;
const MOON_DISC_ANGULAR_RADIUS: f32 = 0.30 * 0.0174533;

fn body_disc(dir: vec3f, body_dir: vec3f, outer_e: vec3f, angular_radius: f32, cap: f32) -> vec3f {
    let cos_r = cos(angular_radius);
    let cos_d = dot(dir, body_dir);
    if (cos_d < cos_r - 0.0006) { return vec3f(0.0); }
    let edge = smoothstep(cos_r - 0.0006, cos_r + 0.00005, cos_d);
    // r01: 0 at centre, 1 at the limb (invert the edge smoothstep's domain cheaply via the angle itself).
    let ang = acos(clamp(cos_d, -1.0, 1.0));
    let r01 = clamp(ang / angular_radius, 0.0, 1.0);
    let omega = 2.0 * PI * (1.0 - cos(angular_radius));
    let elev = asin(clamp(body_dir.y, -1.0, 1.0));
    let t = disc_transmittance(elev);
    let l = (outer_e / max(omega, 1e-8)) * t * limb_darkening(r01);
    return soft_cap(l, cap) * edge * smoothstep(-0.02, 0.01, dir.y);
}

// Radiance of the sun disc (added on top of `sky_radiance`, only for directly visible sky pixels, 3.1.4).
fn sun_disc(dir: vec3f) -> vec3f {
    return body_disc(dir, G.celestial_sun.xyz, vec3f(G.celestial_sun.w), SUN_DISC_ANGULAR_RADIUS, 55.0);
}

// Moon disc: `G.celestial_moon.w` is the moon's luminance at ground (klx); `G.moon_color.xyz` carries the tint.
fn moon_disc(dir: vec3f) -> vec3f {
    let outer = G.moon_color.xyz * 6.0; // the moon's own disc is brighter than the ground it lights (albedo << 1)
    return body_disc(dir, G.celestial_moon.xyz, outer, MOON_DISC_ANGULAR_RADIUS, 40.0);
}
