//! The lighting model: where the sun and moon are, how bright and what colour they are at ground level, which of
//! them is the key (shadow-casting) light, how much uniform fill the night gets, and the exposure the scene wants.
//! OWNER: lighting. Contract: docs/WAVE2.md section 4.
//!
//! Units: illuminance in kilolux (klx), luminance in kilonits, local-light intensity in kilocandela.
//!
//! Sources: docs/references/lighting-shadows-pbr.md (photometric values, exposure), atmosphere-clouds-desert.md
//! (Rayleigh / Mie / ozone coefficients). The air-mass formula is Kasten and Young (1989).

use glam::Vec3;
use std::f32::consts::PI;

/// Site latitude and solar declination. Chosen so that 17.5 h is a usable golden hour: the sun sits about 17 degrees
/// up in the west-north-west, low enough for long warm light, high enough that the 55 m mesa rim does not put the
/// whole basin in shadow. Sunrise is near 05:00 and sunset near 19:00.
pub const LATITUDE_DEG: f32 = 35.0;
pub const DECLINATION_DEG: f32 = 20.0;

/// Illuminance of the sun above the atmosphere, klx.
pub const SUN_OUTER_KLX: f32 = 128.0;

/// Stylised moonlight at ground level with the moon high, klx. Real full moonlight is about 0.0003 klx; film and
/// games light night exteriors far brighter and bluer so silhouettes read ("day for night"). We sit in between.
pub const MOON_KLX: f32 = 0.016;
/// Linear RGB tint of moonlight (cool, slightly desaturated so sand does not turn neon blue).
pub const MOON_TINT: Vec3 = Vec3::new(0.56, 0.72, 1.0);

/// Zenith optical depths per RGB channel.
const TAU_RAYLEIGH: Vec3 = Vec3::new(0.0464, 0.1085, 0.2648);
const TAU_OZONE: Vec3 = Vec3::new(0.0098, 0.0282, 0.0013);
/// Aerosol (dust) optical depth: a few times the clean-air default, for dry desert haze.
const TAU_MIE: f32 = 0.055;

/// World axes: +X east, +Y up, -Z north (so +Z is south).
fn body_direction(hour_angle: f32, declination: f32, latitude: f32) -> Vec3 {
    let (sd, cd) = declination.sin_cos();
    let (sl, cl) = latitude.sin_cos();
    let (sh, ch) = hour_angle.sin_cos();
    let east = -cd * sh;
    let up = sl * sd + cl * cd * ch;
    let south = -cl * sd + sl * cd * ch;
    Vec3::new(east, up, south).normalize()
}

/// Direction TOWARDS the sun at a local solar time in hours (12 = solar noon).
pub fn sun_direction(hours: f32) -> Vec3 {
    let h = (hours.rem_euclid(24.0) - 12.0) * (PI / 12.0);
    body_direction(h, DECLINATION_DEG.to_radians(), LATITUDE_DEG.to_radians())
}

/// Direction TOWARDS the moon. A near-full moon: roughly opposite the sun, on its own lower, more southerly arc, so
/// it is up for the whole night and casts long raking shadows across the basin rather than top-down light.
pub fn moon_direction(hours: f32) -> Vec3 {
    let h = (hours.rem_euclid(24.0) - 12.0) * (PI / 12.0) + PI - 0.35;
    body_direction(h, (-18.0f32).to_radians(), LATITUDE_DEG.to_radians())
}

/// Relative optical air mass for an elevation angle in radians (Kasten and Young 1989). Clamped below the horizon.
pub fn air_mass(elevation: f32) -> f32 {
    let e_deg = elevation.to_degrees().max(-1.0);
    let s = elevation.sin().max(-0.0175);
    1.0 / (s + 0.50572 * (e_deg + 6.07995).powf(-1.6364))
}

/// RGB transmittance of the atmosphere along a ray to a body at this elevation.
pub fn transmittance(elevation: f32) -> Vec3 {
    let m = air_mass(elevation);
    let tau = (TAU_RAYLEIGH + TAU_OZONE + Vec3::splat(TAU_MIE)) * m;
    Vec3::new((-tau.x).exp(), (-tau.y).exp(), (-tau.z).exp())
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Everything the renderer needs to light a frame at a given time of day.
#[derive(Clone, Copy, Debug)]
pub struct SkyLight {
    pub sun_dir: Vec3,
    pub moon_dir: Vec3,
    /// Direct sun illuminance at ground on a surface facing the sun, klx RGB (zero below the horizon).
    pub sun_illuminance: Vec3,
    /// Moonlight at ground, klx RGB, already faded out by twilight and daylight.
    pub moon_illuminance: Vec3,
    /// The shadow-casting directional light: the sun by day, the moon by night, nothing during deep twilight.
    pub key_dir: Vec3,
    pub key_illuminance: Vec3,
    /// 1 in full daylight, 0 at night (smooth through twilight). For effects that just need "how much day".
    pub day: f32,
    /// Uniform irradiance added to ambient so night shadows keep some shape, klx RGB.
    pub ambient_fill: Vec3,
    /// Rough horizontal illuminance from the sky dome, klx (drives exposure and the placeholder ambient).
    pub sky_illuminance: Vec3,
    /// Exposure the scene wants, as EV100.
    pub ev100: f32,
    /// How low and warm the sun is (1 near the horizon, 0 high or at night): shapes the sun-side sky glow.
    pub low_sun: f32,
    /// Irradiance (klx RGB) arriving on surfaces facing +X, -X, +Y, -Y, +Z, -Z from the sky dome and the sun-lit
    /// ground, with `ambient_fill` included. The ambient hook blends these by the squared normal ("ambient cube").
    pub ambient_cube: [Vec3; 6],
}

/// Average albedo of the basin floor, for light bounced up off the ground.
pub const GROUND_ALBEDO: Vec3 = Vec3::new(0.38, 0.30, 0.21);

/// Radiance of the sun-lit (or moon-lit) ground seen from above, kilonits.
pub fn ground_radiance(l: &SkyLight) -> Vec3 {
    GROUND_ALBEDO * (l.key_illuminance * l.key_dir.y.max(0.0) + l.sky_illuminance) / PI
}

/// Un-normalised shape of the sky dome: brighter toward the horizon, and warmer and brighter on the sun's side
/// when the sun is low. `dome_scale` turns this into kilonits.
fn dome_shape(l: &SkyLight, d: Vec3) -> Vec3 {
    let up = d.y.max(0.0);
    let horizon = (1.0 - up).powi(3);
    // Fitted to the sky the sky pass draws (examples/sky_measure.rs, 15 Dec 2026): the horizon is about 1.4 times
    // the zenith with a high sun and 4 to 6 times with a low sun, because the zenith darkens as the sun drops.
    let sun_el = l.sun_dir.y.clamp(-1.0, 1.0).asin();
    let zenith = 0.22 + 0.48 * smoothstep(25f32.to_radians(), 70f32.to_radians(), sun_el);
    let base = zenith + horizon;
    let sun_xz = Vec3::new(l.sun_dir.x, 0.0, l.sun_dir.z).normalize_or_zero();
    let d_xz = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
    let toward = d_xz.dot(sun_xz).max(0.0);
    let glow = toward * toward * (1.0 - up) * (1.0 - up) * l.low_sun;
    let lum = luminance(l.sky_illuminance).max(1e-9);
    let sky_tint = l.sky_illuminance / lum;
    let warm = if luminance(l.sun_illuminance) > 1e-6 { l.sun_illuminance / luminance(l.sun_illuminance) } else { sky_tint };
    sky_tint.lerp(warm, 0.6 * glow) * (base + 2.4 * glow)
}

/// Sky (upper hemisphere) or ground (lower) radiance in direction `d`, kilonits. `scale` from `dome_scale`.
pub fn dome_radiance(l: &SkyLight, d: Vec3, scale: f32) -> Vec3 {
    if d.y >= 0.0 {
        dome_shape(l, d) * scale
    } else {
        ground_radiance(l)
    }
}

const DOME_SAMPLES: usize = 256;
fn dome_dir(i: usize) -> Vec3 {
    // Fibonacci sphere: an even, deterministic set of directions.
    let y = 1.0 - (2.0 * i as f32 + 1.0) / DOME_SAMPLES as f32;
    let r = (1.0 - y * y).max(0.0).sqrt();
    let a = i as f32 * 2.399_963_1;
    Vec3::new(r * a.cos(), y, r * a.sin())
}

/// Scale that makes the dome deliver exactly `sky_illuminance` (by luminance) on an upward-facing surface.
pub fn dome_scale(l: &SkyLight) -> f32 {
    let w = 4.0 * PI / DOME_SAMPLES as f32;
    let mut e = 0.0;
    for i in 0..DOME_SAMPLES {
        let d = dome_dir(i);
        if d.y > 0.0 {
            e += luminance(dome_shape(l, d)) * d.y * w;
        }
    }
    luminance(l.sky_illuminance) / e.max(1e-9)
}

fn build_ambient_cube(l: &SkyLight) -> [Vec3; 6] {
    const AXES: [Vec3; 6] = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
    let scale = dome_scale(l);
    let w = 4.0 * PI / DOME_SAMPLES as f32;
    let mut cube = [Vec3::ZERO; 6];
    for i in 0..DOME_SAMPLES {
        let d = dome_dir(i);
        let rad = dome_radiance(l, d, scale);
        for (f, n) in AXES.iter().enumerate() {
            let c = n.dot(d);
            if c > 0.0 {
                cube[f] += rad * (c * w);
            }
        }
    }
    // Daylight fill: a modest lift standing in for light bounced between buildings, cliffs and props, which the
    // dome + flat-ground model cannot see (replaced by probe GI when that exists).
    let fill_boost = 1.0 + 0.3 * l.day;
    for c in &mut cube {
        *c = *c * fill_boost + l.ambient_fill;
    }
    cube
}

impl SkyLight {
    pub fn at_time(hours: f32) -> Self {
        let sun_dir = sun_direction(hours);
        let moon_dir = moon_direction(hours);
        let sun_el = sun_dir.y.clamp(-1.0, 1.0).asin();
        let moon_el = moon_dir.y.clamp(-1.0, 1.0).asin();

        // Sun: extinction through the air mass, then a short fade as the disc crosses the horizon.
        let sun_up = smoothstep((-1.2f32).to_radians(), 0.8f32.to_radians(), sun_el);
        let sun_illuminance = transmittance(sun_el) * SUN_OUTER_KLX * sun_up;

        // Day factor for sky brightness: the sky stays lit a little after the sun has set (civil twilight).
        let day = smoothstep((-7.0f32).to_radians(), 4.0f32.to_radians(), sun_el);
        let deep_night = 1.0 - smoothstep((-12.0f32).to_radians(), (-5.0f32).to_radians(), sun_el);

        // Moon: only once the sky is dark, and faded near its own horizon.
        let moon_up = smoothstep(0.0, 9.0f32.to_radians(), moon_el);
        let moon_extinction = 0.55 + 0.45 * smoothstep(0.0, 35.0f32.to_radians(), moon_el);
        let moon_illuminance = MOON_TINT * MOON_KLX * moon_up * moon_extinction * deep_night;

        // Key light. The sun's fade reaches zero before the moon's begins, so the switch happens at zero intensity.
        let (key_dir, key_illuminance) = if luminance(sun_illuminance) >= luminance(moon_illuminance) {
            (sun_dir, sun_illuminance)
        } else {
            (moon_dir, moon_illuminance)
        };

        // Sky dome illuminance on a horizontal surface: about 18 klx with a high sun, falling through twilight to a
        // dark blue night sky. Colour shifts from blue to a warmer, greyer tone when the sun is low.
        let high = sun_el.sin().max(0.0);
        // Tints are normalised to luminance 1 so the numbers beside them are klx.
        // Levels fitted to the light the drawn sky delivers to the ground (examples/sky_measure.rs): 15.3 klx with
        // the sun 70 degrees up, 12.3 at 35 degrees, 8.2 at 17 degrees. Before 15 Dec 2026 these were about a
        // quarter higher (5 + 15 x, and 6.0), tuned by eye against a sky that was itself drawn too bright.
        let sky_day = Vec3::new(0.752, 1.023, 1.504) * (4.0 + 12.0 * high.powf(0.6));
        let sky_low = Vec3::new(1.083, 0.972, 1.139) * 5.1;
        let low_mix = 1.0 - smoothstep(4.0f32.to_radians(), 30.0f32.to_radians(), sun_el);
        let twilight = smoothstep((-16.0f32).to_radians(), 0.0, sun_el);
        let sky_night = Vec3::new(0.30, 0.42, 0.78) * 0.0016;
        let sky_illuminance = sky_day.lerp(sky_low, low_mix) * day * twilight.max(0.02) + sky_night * (1.0 - day);

        // Night fill: enough that unlit, unmoonlit surfaces keep a hint of form instead of clipping to black.
        let ambient_fill = Vec3::new(0.34, 0.46, 0.80) * 0.0011 * (1.0 - day);

        // Exposure: incident-light metering. Meter the sky plus the key light on a surface tilted part-way toward it,
        // so low sun does not blow out vertical faces, then bias for mood (night is held about half a stop under).
        // At night the eye also adapts to the lamp pools, so metering never drops below a lamp-lit floor.
        let key_h = luminance(key_illuminance) * (key_dir.y.max(0.0) * 0.6 + 0.4);
        let lamp_floor = 0.030 * (1.0 - day);
        let metered = (luminance(sky_illuminance) + key_h + lamp_floor).max(1e-5);
        let mood = -0.5 * (1.0 - day) + 0.2 * low_mix * day;
        // exposure multiplier = pi / metered (a white card under the metered light lands at 1.0), expressed as EV100.
        let mult = PI / metered * 2f32.powf(mood);
        let ev100 = ev100_from_multiplier(mult);

        let low_sun = (1.0 - smoothstep(8.0f32.to_radians(), 45.0f32.to_radians(), sun_el)) * sun_up;
        let mut l = Self { sun_dir, moon_dir, sun_illuminance, moon_illuminance, key_dir, key_illuminance, day, ambient_fill, sky_illuminance, ev100, low_sun, ambient_cube: [Vec3::ZERO; 6] };
        l.ambient_cube = build_ambient_cube(&l);
        l
    }
}

/// Pre-exposure multiplier for radiance in kilonits at a given EV100 (ISO 100, saturation-based: 1 / (1.2 * 2^EV) per nit).
pub fn multiplier_from_ev100(ev100: f32) -> f32 {
    1000.0 / (1.2 * 2f32.powf(ev100))
}

pub fn ev100_from_multiplier(mult: f32) -> f32 {
    (1000.0 / (1.2 * mult.max(1e-12))).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_path_is_sane() {
        let noon = sun_direction(12.0);
        assert!(noon.y > 0.95, "summer noon sun is high: {noon:?}");
        assert!(noon.x.abs() < 1e-3);
        let gold = sun_direction(17.5);
        let el = gold.y.asin().to_degrees();
        assert!((12.0..24.0).contains(&el), "golden hour elevation {el}");
        assert!(gold.x < -0.8, "afternoon sun is in the west");
        assert!(sun_direction(23.0).y < -0.3);
        // Sunset between 18:30 and 19:30.
        assert!(sun_direction(18.5).y > 0.0 && sun_direction(19.5).y < 0.0);
    }

    #[test]
    fn moon_is_up_all_night() {
        for h in [21.0, 23.0, 1.0, 3.0] {
            assert!(moon_direction(h).y > 0.15, "moon low at {h}: {:?}", moon_direction(h));
        }
        assert!(moon_direction(12.0).y < 0.0);
    }

    #[test]
    fn sun_reddens_and_dims_toward_the_horizon() {
        let hi = transmittance(60f32.to_radians());
        let lo = transmittance(5f32.to_radians());
        assert!(luminance(hi) > 0.75 && luminance(hi) < 0.95);
        assert!(luminance(lo) < luminance(hi) * 0.6);
        assert!(lo.x / lo.z > 2.5 * (hi.x / hi.z));
        assert!((air_mass(PI / 2.0) - 1.0).abs() < 0.01);
        assert!((air_mass(0.0) - 38.0).abs() < 3.0);
    }

    #[test]
    fn key_light_never_pops() {
        // Sweep a full day in one-minute steps: key illuminance may only change smoothly, and whenever the key
        // direction jumps (sun <-> moon) the light must be essentially off.
        let mut prev = SkyLight::at_time(0.0);
        for i in 1..=(24 * 60) {
            let cur = SkyLight::at_time(i as f32 / 60.0);
            let (a, b) = (luminance(prev.key_illuminance), luminance(cur.key_illuminance));
            assert!((a - b).abs() < 2.5, "illuminance jump at minute {i}: {a} -> {b}");
            if prev.key_dir.dot(cur.key_dir) < 0.9 {
                assert!(a < 1e-4 && b < 1e-4, "key light switched while lit at minute {i}: {a} {b}");
            }
            prev = cur;
        }
    }

    #[test]
    fn ambient_cube_matches_the_dome() {
        for h in [6.0, 9.0, 12.0, 15.0, 17.5, 18.6, 21.0, 23.0, 2.0] {
            let l = SkyLight::at_time(h);
            let boost = 1.0 + 0.3 * l.day;
            let up = (l.ambient_cube[2] - l.ambient_fill) / boost;
            // An upward surface receives exactly the model's sky illuminance.
            let (a, b) = (luminance(up), luminance(l.sky_illuminance));
            assert!((a - b).abs() <= 0.02 * b.max(1e-6), "hour {h}: up face {a} vs sky {b}");
            // A downward surface receives the ground bounce (pi * ground radiance), never more than the ground reflects.
            let down = luminance(l.ambient_cube[3] - l.ambient_fill) / boost;
            let ground = luminance(ground_radiance(&l)) * PI;
            assert!((down - ground).abs() <= 0.03 * ground.max(1e-6), "hour {h}: down face {down} vs ground {ground}");
            for c in l.ambient_cube {
                assert!(c.is_finite() && c.min_element() >= 0.0);
            }
        }
        // Golden hour: the wall facing the sun's side of the sky gets more ambient than the opposite wall.
        let l = SkyLight::at_time(17.5);
        let (toward, away) = if l.sun_dir.x < 0.0 { (l.ambient_cube[1], l.ambient_cube[0]) } else { (l.ambient_cube[0], l.ambient_cube[1]) };
        assert!(luminance(toward) > luminance(away) * 1.08);
        // Sun to sky balance on open ground: direct light dominates by day.
        for (h, lo, hi) in [(12.0, 4.0, 8.0), (17.5, 2.0, 6.0)] {
            let l = SkyLight::at_time(h);
            let ratio = luminance(l.key_illuminance) * l.key_dir.y / luminance(l.sky_illuminance);
            assert!(ratio > lo && ratio < hi, "hour {h}: sun:sky horizontal ratio {ratio}");
        }
    }

    #[test]
    fn exposure_tracks_the_day() {
        let noon = SkyLight::at_time(12.0);
        let gold = SkyLight::at_time(17.5);
        let night = SkyLight::at_time(23.0);
        assert!(luminance(noon.sun_illuminance) > 95.0 && luminance(noon.sun_illuminance) < 125.0);
        assert!(luminance(gold.sun_illuminance) > 45.0 && luminance(gold.sun_illuminance) < 95.0);
        assert!(noon.ev100 > 13.5 && noon.ev100 < 16.0, "noon ev {}", noon.ev100);
        assert!(gold.ev100 > 11.5 && gold.ev100 < 14.5, "golden ev {}", gold.ev100);
        assert!(night.ev100 > 1.0 && night.ev100 < 6.0, "night ev {}", night.ev100);
        assert!(luminance(night.key_illuminance) > 0.001, "moon lights the night");
        let m = multiplier_from_ev100(noon.ev100);
        assert!((ev100_from_multiplier(m) - noon.ev100).abs() < 1e-3);
    }
}
