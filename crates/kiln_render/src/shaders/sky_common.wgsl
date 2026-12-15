// sky_common.wgsl: shared physically based atmosphere maths (Hillaire 2020 / EGSR), desert-tuned.
// OWNER: atmosphere engineer. Mirrors src/atmosphere.rs by hand (no codegen bridge in this from-scratch
// engine) -- keep the two in sync. Included by sky_luts.wgsl (compute LUT builders) only; sky_model.wgsl /
// ambient.wgsl do NOT include this (they only ever sample the finished LUTs through group 1, so they stay
// compilable inside forward.wgsl's pipeline, which has no private group 3).
// Units: kilometres and inverse-kilometres inside this file (docs/references/atmosphere-clouds-desert.md 3.1.1).
// Self-contained (does NOT #include common.wgsl): the compute shaders that use this file are fully private
// (their own @group(0), not the frozen frame/lighting/material groups), so this file supplies its own PI.

const PI: f32 = 3.14159265359;

const R_GROUND_KM: f32 = 6360.0;
const R_TOP_KM: f32 = 6460.0;

const RAYLEIGH_SCATTER: vec3f = vec3f(5.802e-3, 13.558e-3, 33.1e-3); // per km (per-m table x 1000)
const RAYLEIGH_SCALE_HEIGHT_KM: f32 = 8.0;

// Desert golden-hour Mie (atmosphere-clouds-desert.md 3.1.6): x5 the Earth-clean-air default, lower g, higher
// scale height (lofted dust).
const MIE_SCATTER: f32 = 3.996e-3 * 5.0;
// Absorption: the reference implementation uses EXTINCTION 4.40e-3 per km for clean air, i.e. absorption
// 4.40e-3 - 3.996e-3 = 0.444e-3 (aerosol single-scattering albedo 0.9). Until 15 Dec 2026 this constant held the
// extinction value as if it were absorption, which made haze swallow half the light it met.
const MIE_ABSORB: f32 = 0.444e-3 * 5.0;
const MIE_G: f32 = 0.70;
const MIE_SCALE_HEIGHT_KM: f32 = 2.5;

const OZONE_ABSORB: vec3f = vec3f(0.650e-3, 1.881e-3, 0.085e-3);
const OZONE_CENTER_KM: f32 = 25.0;
const OZONE_WIDTH_KM: f32 = 15.0;

const GROUND_ALBEDO: f32 = 0.35;
const MULTI_SCATTER_FACTOR: f32 = 1.0; // artist scalar on Psi_ms (3.1.3); 1 = physical

fn density_rayleigh(h_km: f32) -> f32 { return exp(-max(h_km, 0.0) / RAYLEIGH_SCALE_HEIGHT_KM); }
fn density_mie(h_km: f32) -> f32 { return exp(-max(h_km, 0.0) / MIE_SCALE_HEIGHT_KM); }
fn density_ozone(h_km: f32) -> f32 { return max(1.0 - abs(h_km - OZONE_CENTER_KM) / OZONE_WIDTH_KM, 0.0); }

fn scattering_rayleigh(h_km: f32) -> vec3f { return RAYLEIGH_SCATTER * density_rayleigh(h_km); }
fn scattering_mie(h_km: f32) -> f32 { return MIE_SCATTER * density_mie(h_km); }
fn extinction(h_km: f32) -> vec3f {
    return scattering_rayleigh(h_km) + vec3f(MIE_SCATTER + MIE_ABSORB) * density_mie(h_km) + OZONE_ABSORB * density_ozone(h_km);
}

fn rayleigh_phase(c: f32) -> f32 { return (3.0 / (16.0 * PI)) * (1.0 + c * c); }
fn mie_phase(g: f32, c: f32) -> f32 {
    let num = 3.0 * (1.0 - g * g) * (1.0 + c * c);
    let den = 8.0 * PI * (2.0 + g * g) * pow(max(1.0 + g * g - 2.0 * g * c, 1e-6), 1.5);
    return num / den;
}

// Stable ray-sphere distance to the OUTER boundary of a sphere `radius_km`, from radial distance `r_km` along a
// ray with zenith cosine `mu` (3.1.1: avoid catastrophic cancellation via `c = (r-R)*(r+R)`).
fn distance_to_boundary(r_km: f32, mu: f32, radius_km: f32) -> f32 {
    let b = r_km * mu;
    let c = (r_km - radius_km) * (r_km + radius_km);
    let disc = b * b - c;
    if (disc < 0.0) { return 0.0; }
    let sq = sqrt(disc);
    let t_near = -b - sq;
    let t_far = -b + sq;
    return select(max(t_far, 0.0), t_near, t_near > 0.0);
}
fn distance_to_top(r_km: f32, mu: f32) -> f32 { return distance_to_boundary(r_km, mu, R_TOP_KM); }
// Returns the distance to the ground, or -1.0 if the ray (pointing up, mu>=0 can never hit) misses it.
fn distance_to_ground(r_km: f32, mu: f32) -> f32 {
    if (mu >= 0.0) { return -1.0; }
    let b = r_km * mu;
    let c = (r_km - R_GROUND_KM) * (r_km + R_GROUND_KM);
    let disc = b * b - c;
    if (disc < 0.0) { return -1.0; }
    let t = -b - sqrt(disc);
    return select(-1.0, t, t > 0.0);
}

// Exact half-texel sub-uv mapping pair (3.1.3; NOT Bruneton/S2's `fromUnitToSubUvs`, which is not an exact
// inverse of its own partner -- this pair is).
fn to_subuv(u: f32, n: f32) -> f32 { return (u * (n - 1.0) + 0.5) / n; }
fn from_subuv(uv: f32, n: f32) -> f32 { return (uv * n - 0.5) / max(n - 1.0, 1.0); }

const TRANSMITTANCE_W: f32 = 256.0;
const TRANSMITTANCE_H: f32 = 64.0;

// Forward mapping (3.1.3): texel (r,mu) -> sub-uv (before the half-texel transform).
fn transmittance_rmu_to_subuv(r_km: f32, mu: f32) -> vec2f {
    let h = sqrt(max(R_TOP_KM * R_TOP_KM - R_GROUND_KM * R_GROUND_KM, 0.0));
    let rho = sqrt(max(r_km * r_km - R_GROUND_KM * R_GROUND_KM, 0.0));
    let d_min = R_TOP_KM - r_km;
    let d_max = rho + h;
    let disc = r_km * r_km * mu * mu - r_km * r_km + R_TOP_KM * R_TOP_KM;
    let d = max(-r_km * mu + sqrt(max(disc, 0.0)), 0.0);
    let ux = (d - d_min) / max(d_max - d_min, 1e-6);
    let uy = rho / max(h, 1e-6);
    return vec2f(ux, uy);
}
// Inverse (3.1.3): sub-uv -> (r, mu).
fn transmittance_subuv_to_rmu(uv: vec2f) -> vec2f {
    let h = sqrt(max(R_TOP_KM * R_TOP_KM - R_GROUND_KM * R_GROUND_KM, 0.0));
    let rho = h * uv.y;
    let r = sqrt(rho * rho + R_GROUND_KM * R_GROUND_KM);
    let d_min = R_TOP_KM - r;
    let d_max = rho + h;
    let d = d_min + uv.x * (d_max - d_min);
    var mu = 1.0;
    if (d > 0.0) {
        mu = clamp((h * h - rho * rho - d * d) / max(2.0 * r * d, 1e-6), -1.0, 1.0);
    }
    return vec2f(r, mu);
}

const MULTISCATTER_N: f32 = 32.0;
fn multiscatter_uv_to_rmu(uv: vec2f) -> vec2f {
    let mu_sun = 2.0 * uv.x - 1.0;
    let h_km = uv.y * (R_TOP_KM - R_GROUND_KM);
    return vec2f(R_GROUND_KM + h_km, mu_sun);
}
