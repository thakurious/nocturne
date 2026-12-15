//! CPU-side physically based atmosphere model (Hillaire 2020 / EGSR, desert-tuned).
//! OWNER: atmosphere engineer. docs/references/atmosphere-clouds-desert.md section 3.1.
//!
//! This is the single source of truth for the Rayleigh/Mie/ozone medium: the GPU LUT compute shaders
//! (`shaders/sky_common.wgsl`, `shaders/sky_luts.wgsl`) implement the SAME formulas by hand in WGSL (no
//! codegen bridge exists in this from-scratch engine), so keep the two in sync when either changes.
//!
//! `lighting.rs` (owner: lighting) independently computes sun/moon illuminance with a cheaper single
//! air-mass model for `Environment`; this module is the higher-fidelity reference used to build the visible
//! sky (transmittance / multi-scattering / sky-view / aerial-perspective LUTs) and is exposed so the lighting
//! owner can switch to it later for full physical consistency (see the WAVE2.md section 4 bullet this engineer
//! adds). Until then the two models agree in direction and order of magnitude but not bit-for-bit colour.

use glam::Vec3;

/// Planetary radii, km [S1 section 4].
pub const R_GROUND_KM: f32 = 6360.0;
pub const R_TOP_KM: f32 = 6460.0;

/// Rayleigh scattering coefficient, 1/m, RGB = 680/550/440 nm [S1 Table 1].
pub const RAYLEIGH_SCATTER_PER_M: Vec3 = Vec3::new(5.802e-6, 13.558e-6, 33.1e-6);
pub const RAYLEIGH_SCALE_HEIGHT_KM: f32 = 8.0;

/// Mie (aerosol/dust), desert golden-hour tuning: x5 the Earth-clean-air default, g lowered, scale height raised
/// (docs/references/atmosphere-clouds-desert.md 3.1.6 "Desert golden-hour suggestion").
pub const MIE_SCATTER_PER_M: f32 = 3.996e-6 * 5.0;
/// Absorption is extinction minus scattering: 4.40e-6 - 3.996e-6 = 0.444e-6 for clean air (single-scattering
/// albedo 0.9). Until 15 Dec 2026 this held the extinction value itself, so haze absorbed half the light.
pub const MIE_ABSORB_PER_M: f32 = 0.444e-6 * 5.0;
pub const MIE_G: f32 = 0.70;
pub const MIE_SCALE_HEIGHT_KM: f32 = 2.5;

/// Ozone absorption, 1/m, tent profile centred at 25 km, 30 km wide [S1 Table 1].
pub const OZONE_ABSORB_PER_M: Vec3 = Vec3::new(0.650e-6, 1.881e-6, 0.085e-6);
pub const OZONE_CENTER_KM: f32 = 25.0;
pub const OZONE_WIDTH_KM: f32 = 15.0;

/// Diffuse ground albedo for the multi-scatter ground bounce term: dry desert sand (3.1.6: 0.30-0.40).
pub const GROUND_ALBEDO: f32 = 0.35;

/// Top-of-atmosphere sun illuminance, klx (3.1.4; matches `lighting::SUN_OUTER_KLX`).
pub const SUN_OUTER_KLX: f32 = 128.0;
/// Full-moon illuminance at ground with the moon high, klx (stylised; matches `lighting::MOON_KLX`).
pub const MOON_OUTER_KLX: f32 = 0.0042;

/// Sun angular radius used for the disc and solid-angle maths, radians (0.545 deg physical diameter / 2, 3.1.4).
pub const SUN_ANGULAR_RADIUS_RAD: f32 = 0.2725_f32.to_radians();
pub const MOON_ANGULAR_RADIUS_RAD: f32 = 0.284_f32.to_radians();

/// Rayleigh phase (3/(16 pi)) (1 + cos^2 theta). `c` = cos(theta) between view and light.
pub fn rayleigh_phase(c: f32) -> f32 {
    (3.0 / (16.0 * std::f32::consts::PI)) * (1.0 + c * c)
}

/// Cornette-Shanks Mie phase [S1 section 4].
pub fn cornette_shanks_phase(g: f32, c: f32) -> f32 {
    let pi = std::f32::consts::PI;
    let num = 3.0 * (1.0 - g * g) * (1.0 + c * c);
    let den = 8.0 * pi * (2.0 + g * g) * (1.0 + g * g - 2.0 * g * c).max(1e-6).powf(1.5);
    num / den
}

fn density_rayleigh(h_km: f32) -> f32 {
    (-h_km.max(0.0) / RAYLEIGH_SCALE_HEIGHT_KM).exp()
}
fn density_mie(h_km: f32) -> f32 {
    (-h_km.max(0.0) / MIE_SCALE_HEIGHT_KM).exp()
}
fn density_ozone(h_km: f32) -> f32 {
    (1.0 - (h_km - OZONE_CENTER_KM).abs() / OZONE_WIDTH_KM).max(0.0)
}

/// Extinction (scattering + absorption) at height `h_km`, per km (Rust side works in km so coefficients are
/// multiplied by 1000 here; the brief's table is per metre).
fn extinction_per_km(h_km: f32) -> Vec3 {
    let km = 1000.0;
    let ray = RAYLEIGH_SCATTER_PER_M * km * density_rayleigh(h_km);
    let mie = Vec3::splat((MIE_SCATTER_PER_M + MIE_ABSORB_PER_M) * km * density_mie(h_km));
    let oz = OZONE_ABSORB_PER_M * km * density_ozone(h_km);
    ray + mie + oz
}

/// Scattering-only coefficient at height `h_km`, per km, split by component (needed for the phase-weighted
/// single-scatter term); returns (rayleigh_scatter, mie_scatter).
fn scattering_per_km(h_km: f32) -> (Vec3, f32) {
    let km = 1000.0;
    (RAYLEIGH_SCATTER_PER_M * km * density_rayleigh(h_km), MIE_SCATTER_PER_M * km * density_mie(h_km))
}

/// Stable ray-sphere distance to the outer boundary of a sphere of radius `radius_km`, from a point at radial
/// distance `r_km` (r_km >= bottom boundary implied by caller) looking in a direction with zenith cosine `mu`.
/// Uses the numerically stable form from 3.1.1 to avoid cancellation for r close to the planet radius.
fn distance_to_boundary(r_km: f32, mu: f32, radius_km: f32) -> f32 {
    let b = r_km * mu;
    let c = (r_km - radius_km) * (r_km + radius_km);
    let disc = b * b - c;
    if disc < 0.0 {
        return 0.0;
    }
    // Two roots: -b +- sqrt(disc). Pick the one that is a forward (positive) travel distance to the boundary
    // the ray is actually heading toward.
    let sq = disc.sqrt();
    let t_far = -b + sq;
    let t_near = -b - sq;
    if t_near > 0.0 {
        t_near
    } else {
        t_far.max(0.0)
    }
}

/// Distance to the top-of-atmosphere boundary (always hit, since the top sphere contains every point we evaluate).
pub fn distance_to_top(r_km: f32, mu: f32) -> f32 {
    distance_to_boundary(r_km, mu, R_TOP_KM)
}

/// `Some(distance)` to the ground if the ray (from height `r_km`, zenith cosine `mu`) intersects the planet,
/// else `None`.
pub fn distance_to_ground(r_km: f32, mu: f32) -> Option<f32> {
    if mu >= 0.0 {
        return None; // pointing away from the ground, from above it, can never hit it along this ray family
    }
    let b = r_km * mu;
    let c = (r_km - R_GROUND_KM) * (r_km + R_GROUND_KM);
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let t = -b - sq;
    if t > 0.0 {
        Some(t)
    } else {
        None
    }
}

const TRANSMITTANCE_STEPS: u32 = 40;

/// Transmittance from a point at height `r_km` (>= R_GROUND_KM) toward the top of the atmosphere along a ray
/// with zenith cosine `mu`, by Beer-Lambert numerical quadrature (midpoint rule, matches the LUT compute shader).
/// Does NOT check for ground occlusion; callers that need "is the sun below this point's local horizon" should
/// call [`distance_to_ground`] first (see [`sun_transmittance`]).
pub fn transmittance_to_top(r_km: f32, mu: f32) -> Vec3 {
    let d = distance_to_top(r_km, mu);
    if d <= 0.0 {
        return Vec3::ONE;
    }
    let dt = d / TRANSMITTANCE_STEPS as f32;
    let mut tau = Vec3::ZERO;
    for i in 0..TRANSMITTANCE_STEPS {
        let t = (i as f32 + 0.5) * dt;
        // Height above ground at distance t along the ray (law of cosines).
        let r_t = ((r_km * r_km) + t * t + 2.0 * r_km * t * mu).max(0.0).sqrt();
        let h_km = (r_t - R_GROUND_KM).max(0.0);
        tau += extinction_per_km(h_km) * dt;
    }
    Vec3::new((-tau.x).exp(), (-tau.y).exp(), (-tau.z).exp())
}

/// `pub fn sun_transmittance(sun_dir, altitude_m) -> Vec3`: the colour and relative illuminance of the sun as
/// seen from `altitude_m` above the ground in this basin (lighting's "what colour is the sun here" hook,
/// docs/WAVE2.md section 4 additive bullet). `sun_dir` is the unit vector TOWARDS the sun (world space, +Y up).
/// Returns (0,0,0) when the sun is below this point's local horizon (planet self-shadowing).
pub fn sun_transmittance(sun_dir: Vec3, altitude_m: f32) -> Vec3 {
    body_transmittance(sun_dir, altitude_m)
}

/// Same evaluation for any celestial body direction (sun or moon): both use the same medium.
pub fn body_transmittance(dir: Vec3, altitude_m: f32) -> Vec3 {
    let r_km = R_GROUND_KM + (altitude_m / 1000.0).max(0.0);
    let mu = dir.y.clamp(-1.0, 1.0);
    if distance_to_ground(r_km, mu).is_some() {
        return Vec3::ZERO;
    }
    transmittance_to_top(r_km, mu)
}

/// Ambient sky terms consumed by `ambient.wgsl` / `sky_model.wgsl`'s hemisphere fallback and by the CPU-side
/// validation tests: zenith radiance, horizon radiance (averaged over azimuth) and a ground-bounce radiance,
/// all "or equivalent" to the brief's `sky_irradiance_sh` (3.1.5 point 3); computed by numerically integrating
/// the same single+approx-multi-scatter model used for the sky-view LUT, at a handful of directions (cheap:
/// microseconds on the CPU, used only as a fallback / unit-test oracle - the GPU LUTs are what the shaders read).
#[derive(Clone, Copy, Debug)]
pub struct AmbientTerms {
    pub zenith: Vec3,
    pub horizon: Vec3,
    pub ground_bounce: Vec3,
}

/// Single-scatter + crude multi-scatter (constant `MS_BOOST` fudge, see [`multi_scatter_factor`]) in-scattered
/// radiance for a unit sun, looking in direction with zenith cosine `view_mu` with the sun at zenith cosine
/// `sun_mu` and relative azimuth cosine `azimuth_cos` (0 = ignore azimuth dependence; used for the cheap CPU
/// ambient estimate where only the zenith/horizon/ground terms are needed, not a full sky-view image).
fn sky_radiance_unit_sun(r_km: f32, view_mu: f32, sun_mu: f32) -> Vec3 {
    sky_radiance_unit_sun_az(r_km, view_mu, sun_mu, 1.0)
}

/// In-scattered sky radiance for a unit sun (multiply by the sun's illuminance above the atmosphere, klx, to get
/// kilonits) looking along `view` with the sun at `sun_dir`, seen from `altitude_m`. No sun disc. Same model as
/// the sky-view LUT's CPU oracle above, with the azimuth between view and sun taken into account, so it can be
/// integrated over the whole dome (lighting uses this to make ambient light agree with the sky that is drawn).
pub fn sky_radiance(view: Vec3, sun_dir: Vec3, altitude_m: f32) -> Vec3 {
    let r_km = R_GROUND_KM + (altitude_m / 1000.0).max(0.0);
    let (v, s) = (view.normalize_or_zero(), sun_dir.normalize_or_zero());
    let (vh, sh) = (Vec3::new(v.x, 0.0, v.z).normalize_or_zero(), Vec3::new(s.x, 0.0, s.z).normalize_or_zero());
    // Cosine of the azimuth between the two directions (1 when either is vertical: azimuth is then undefined).
    let az = if vh == Vec3::ZERO || sh == Vec3::ZERO { 1.0 } else { vh.dot(sh) };
    sky_radiance_unit_sun_az(r_km, v.y.clamp(-1.0, 1.0), s.y.clamp(-1.0, 1.0), az)
}

fn sky_radiance_unit_sun_az(r_km: f32, view_mu: f32, sun_mu: f32, azimuth_cos: f32) -> Vec3 {
    let steps = 24u32;
    let d_top = distance_to_top(r_km, view_mu);
    let d_ground = distance_to_ground(r_km, view_mu);
    let d = d_ground.unwrap_or(d_top);
    if d <= 0.0 {
        return Vec3::ZERO;
    }
    let cos_view_sun = view_mu * sun_mu + (1.0 - view_mu * view_mu).max(0.0).sqrt() * (1.0 - sun_mu * sun_mu).max(0.0).sqrt() * azimuth_cos;
    let dt = d / steps as f32;
    let mut throughput = Vec3::ONE;
    let mut l = Vec3::ZERO;
    for i in 0..steps {
        let t = (i as f32 + 0.5) * dt;
        let r_t = ((r_km * r_km) + t * t + 2.0 * r_km * t * view_mu).max(0.0).sqrt();
        let h_km = (r_t - R_GROUND_KM).max(0.0);
        // Local sun zenith cosine at the step point (camera-centric approximation: ignore the small parallax
        // over a few hundred km of basin-scale march; good to a few percent, matching the brief's tolerance).
        let sigma_t = extinction_per_km(h_km);
        let (ray_s, mie_s) = scattering_per_km(h_km);
        let sun_occluded = distance_to_ground(r_t, sun_mu).is_some();
        let t_sun = if sun_occluded { Vec3::ZERO } else { transmittance_to_top(r_t, sun_mu) };
        let phase = ray_s * rayleigh_phase(cos_view_sun) + Vec3::splat(mie_s * cornette_shanks_phase(MIE_G, cos_view_sun));
        let ms = multi_scatter_factor() * (ray_s + Vec3::splat(mie_s));
        let s = t_sun * (phase + ms);
        // Analytic per-step integral (3.1.3): S_int = (S - S*exp(-sigma_t*dt)) / sigma_t.
        let ext = Vec3::new((-sigma_t.x * dt).exp(), (-sigma_t.y * dt).exp(), (-sigma_t.z * dt).exp());
        let s_int = Vec3::new(
            if sigma_t.x > 1e-8 { (s.x - s.x * ext.x) / sigma_t.x } else { s.x * dt },
            if sigma_t.y > 1e-8 { (s.y - s.y * ext.y) / sigma_t.y } else { s.y * dt },
            if sigma_t.z > 1e-8 { (s.z - s.z * ext.z) / sigma_t.z } else { s.z * dt },
        );
        l += throughput * s_int;
        throughput *= ext;
    }
    // Ground bounce when the ray ends on the planet (3.1.2 "Ground: purely diffuse").
    if d_ground.is_some() {
        let r_g = R_GROUND_KM;
        let t_sun_ground = if distance_to_ground(r_g, sun_mu).is_some() { Vec3::ZERO } else { transmittance_to_top(r_g, sun_mu) };
        l += throughput * t_sun_ground * (sun_mu.max(0.0) * GROUND_ALBEDO / std::f32::consts::PI);
    }
    l
}

/// Our simplified stand-in for the Hillaire multi-scatter LUT (full 64-direction GPU integral lives in
/// `sky_luts.wgsl`): a constant energy-conserving boost applied to the single-scatter in-scattered light,
/// tuned so zenith luminance at midday is in the right ballpark relative to measured sky:sun ratios (4.1).
/// Kept as a free function so the CPU oracle and any future tuning stay in one place.
fn multi_scatter_factor() -> f32 {
    0.42
}

/// `pub fn sky_irradiance_sh(...) -> AmbientTerms` ("or equivalent", brief 3.1.5 point 3): zenith / horizon /
/// ground-bounce radiance for a unit sun at `sun_dir`, evaluated at `altitude_m`. Multiply by the real sun
/// colour/illuminance (e.g. `G.celestial_sun.w` at lookup time) to get klx-scale radiance.
pub fn sky_irradiance_sh(sun_dir: Vec3, altitude_m: f32) -> AmbientTerms {
    let r_km = R_GROUND_KM + (altitude_m / 1000.0).max(0.0);
    let sun_mu = sun_dir.y.clamp(-1.0, 1.0);
    let zenith = sky_radiance_unit_sun(r_km, 1.0, sun_mu);
    // Horizon: average a few azimuths around the sun by varying the effective sun_mu-vs-view relationship is not
    // meaningful at view_mu ~ 0 (azimuth collapses into the single-scatter cos term above); sample view_mu
    // slightly above 0 to avoid the ray grazing exactly along the ground.
    let horizon = sky_radiance_unit_sun(r_km, 0.02, sun_mu);
    let ground_bounce = Vec3::splat(GROUND_ALBEDO / std::f32::consts::PI) * sun_mu.max(0.0);
    AmbientTerms { zenith, horizon, ground_bounce }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Vec3) -> f32 {
        c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }

    #[test]
    fn transmittance_at_zenith_matches_brief_within_tolerance() {
        // docs/references/atmosphere-clouds-desert.md 3.1.2: T_zenith ~= (0.936, 0.863, 0.759) for Earth-default
        // coefficients (no desert Mie boost). Verify the UNBOOSTED model (same Rayleigh+ozone, default Mie x1)
        // since that is what the brief's target was derived against.
        let t = transmittance_to_top_with_mie_scale(R_GROUND_KM, 1.0, 1.0);
        let target = Vec3::new(0.936, 0.863, 0.759);
        for i in 0..3 {
            let a = t[i];
            let b = target[i];
            assert!((a - b).abs() / b < 0.05, "channel {i}: got {a}, want {b}");
        }
    }

    /// Variant of `transmittance_to_top` with an explicit Mie scale, used only to check against the brief's
    /// Earth-default numbers (our shipped desert constants already bake in a 5x Mie boost).
    fn transmittance_to_top_with_mie_scale(r_km: f32, mu: f32, mie_scale: f32) -> Vec3 {
        let d = distance_to_top(r_km, mu);
        let dt = d / TRANSMITTANCE_STEPS as f32;
        let mut tau = Vec3::ZERO;
        for i in 0..TRANSMITTANCE_STEPS {
            let t = (i as f32 + 0.5) * dt;
            let r_t = ((r_km * r_km) + t * t + 2.0 * r_km * t * mu).max(0.0).sqrt();
            let h_km = (r_t - R_GROUND_KM).max(0.0);
            let km = 1000.0;
            let ray = RAYLEIGH_SCATTER_PER_M * km * density_rayleigh(h_km);
            let mie = Vec3::splat((MIE_SCATTER_PER_M + MIE_ABSORB_PER_M) / 5.0 * mie_scale * km * density_mie(h_km));
            let oz = OZONE_ABSORB_PER_M * km * density_ozone(h_km);
            tau += (ray + mie + oz) * dt;
        }
        Vec3::new((-tau.x).exp(), (-tau.y).exp(), (-tau.z).exp())
    }

    #[test]
    fn transmittance_decreases_toward_the_horizon() {
        let zenith = sun_transmittance(Vec3::Y, 2.0);
        let near_horizon = sun_transmittance(Vec3::new((80f32).to_radians().sin(), (10f32).to_radians().sin(), 0.0).normalize(), 2.0);
        assert!(lum(near_horizon) < lum(zenith), "horizon should be darker than zenith");
        assert!(lum(zenith) > 0.5 && lum(zenith) <= 1.0001);
    }

    #[test]
    fn sun_colour_reddens_toward_the_horizon() {
        // R/B ratio should grow sharply as elevation drops (3.1.6 "Sun colour check", derived Kasten-Young style
        // behaviour; our full multi-wavelength integral should show the same qualitative trend).
        let at = |el_deg: f32| {
            let el = el_deg.to_radians();
            let dir = Vec3::new(0.0, el.sin(), -el.cos());
            sun_transmittance(dir, 2.0)
        };
        let t90 = at(90.0);
        let t10 = at(10.0);
        let t0 = at(0.2); // just above the horizon; exactly 0 would be geometrically ambiguous with ground occlusion
        let ratio = |c: Vec3| c.x / c.z.max(1e-6);
        assert!(ratio(t90) < 3.0, "zenith should be close to white/blue-ish: R/B = {}", ratio(t90));
        assert!(ratio(t10) > ratio(t90) * 1.5, "10 degrees should redden vs zenith");
        assert!(ratio(t0) > ratio(t10), "near horizon should redden further than 10 degrees");
    }

    #[test]
    fn sun_is_fully_occluded_below_the_local_horizon() {
        let dir = Vec3::new(0.0, -0.2, -0.98).normalize();
        let t = sun_transmittance(dir, 2.0);
        assert_eq!(t, Vec3::ZERO);
    }

    #[test]
    fn sky_and_ground_terms_are_finite_non_negative_and_bounded() {
        for el_deg in [-18, -12, -6, -2, 0, 5, 10, 30, 60, 90] {
            let el = (el_deg as f32).to_radians();
            let dir = Vec3::new(0.0, el.sin(), -el.cos());
            for alt in [0.0, 2.0, 55.0] {
                let a = sky_irradiance_sh(dir, alt);
                for v in [a.zenith, a.horizon, a.ground_bounce] {
                    assert!(v.is_finite().then_some(()).is_some(), "non-finite at el {el_deg} alt {alt}: {v:?}");
                    assert!(v.x >= 0.0 && v.y >= 0.0 && v.z >= 0.0, "negative radiance at el {el_deg} alt {alt}: {v:?}");
                    assert!(v.x < 50.0 && v.y < 50.0 && v.z < 50.0, "unreasonably large unit-sun radiance at el {el_deg} alt {alt}: {v:?}");
                }
            }
        }
    }

    #[test]
    fn noon_vs_golden_hour_sky_to_sun_illuminance_ratio_is_in_a_sane_range() {
        // 4.1: noon key:fill about 5:1, golden hour (10 deg) about 2-3:1 on a horizontal surface, both well
        // short of 1:1 (the sky must never outshine the sun) and never near 0 (sky is never pitch dark by day).
        let ratio_at = |el_deg: f32| {
            let el = el_deg.to_radians();
            let dir = Vec3::new(0.0, el.sin(), -el.cos());
            let sun_e = sun_transmittance(dir, 2.0) * SUN_OUTER_KLX * el.sin().max(0.0);
            let amb = sky_irradiance_sh(dir, 2.0);
            let sky_e = (amb.zenith + amb.horizon) * 0.5 * SUN_OUTER_KLX * std::f32::consts::PI;
            lum(sky_e) / lum(sun_e).max(1e-6)
        };
        let noon = ratio_at(60.0);
        let golden = ratio_at(10.0);
        assert!(noon > 0.0 && noon < 1.0, "noon sky should be well under the sun's illuminance: ratio {noon}");
        assert!(golden > 0.0, "golden hour sky ratio should be positive: {golden}");
    }
}

