//! Dynamic weather state, presets, ground-track stamps and the continuous accumulation/drying integrator
//! (wave 6 W6-4). 100% generic: games own a [`WeatherState`] and call [`Renderer::set_weather`], push
//! [`GroundTrackStamp`]s with [`Renderer::stamp_ground_track`] and optionally supply indoor exclusion boxes
//! with [`Renderer::set_shelter_boxes`]; the renderer derives every shader parameter from them.
//!
//! [`Renderer::set_weather`]: crate::Renderer::set_weather
//! [`Renderer::stamp_ground_track`]: crate::Renderer::stamp_ground_track
//! [`Renderer::set_shelter_boxes`]: crate::Renderer::set_shelter_boxes

use glam::{Vec2, Vec3};
use nocturne_core::Aabb;

/// Convenience weather presets. Every preset is a plain [`WeatherState`] target that can be handed to
/// [`WeatherState::advance`] (or installed directly for instant weather in captures).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WeatherPreset {
    Clear,
    Overcast,
    LightRain,
    HeavyRain,
    Thunderstorm,
    LightSnow,
    Blizzard,
    DustStorm,
}

/// Everything the weather system simulates for the current scene.
///
/// The first ten fields are the public weather contract. `lightning_clock` is an internal deterministic
/// accumulator driven by [`WeatherState::advance`]; leave it at the default (0) when constructing a state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherState {
    /// Falling rain strength, 0..1.
    pub rain_intensity: f32,
    /// Falling snow strength, 0..1.
    pub snow_intensity: f32,
    /// Surface wetness, 0..1 (darkens porous albedo, lowers roughness).
    pub wetness: f32,
    /// Standing water level, 0..1 (fills flat low spots with mirror-like rippled puddles).
    pub puddle_level: f32,
    /// Settled snow blanket, 0..1 (upward-facing surfaces, roofs, rocks, terrain).
    pub snow_cover: f32,
    /// Extra storm wind (m/s) added to `Environment::wind` for foliage, grass and precipitation slant.
    pub wind_boost: Vec2,
    /// Extra storm mist/haze density (1/m) added to `Environment::fog_density`.
    pub fog_boost: f32,
    /// Optional cloud coverage override, e.g. `Some(0.9)` for overcast storm/blizzard skies.
    pub cloud_coverage_override: Option<f32>,
    /// Current lightning flash pulse, 0..1 (deterministically driven during thunderstorms).
    pub lightning_flash: f32,
    /// Internal deterministic lightning schedule clock in seconds (advanced by [`WeatherState::advance`]).
    pub lightning_clock: f32,
}

impl Default for WeatherState {
    fn default() -> Self {
        Self::preset(WeatherPreset::Clear)
    }
}

impl WeatherState {
    /// Build a weather state for `preset`. Intensities, wetness, puddles, snow cover, wind, fog and cloud
    /// override are set to the preset's steady-state target values; pass the state as the `target` of
    /// [`WeatherState::advance`] to ease into it over time from a different current state.
    pub fn preset(preset: WeatherPreset) -> Self {
        let base = Self {
            rain_intensity: 0.0,
            snow_intensity: 0.0,
            wetness: 0.0,
            puddle_level: 0.0,
            snow_cover: 0.0,
            wind_boost: Vec2::ZERO,
            fog_boost: 0.0,
            cloud_coverage_override: None,
            lightning_flash: 0.0,
            lightning_clock: 0.0,
        };
        match preset {
            WeatherPreset::Clear => base,
            WeatherPreset::Overcast => Self {
                wetness: 0.08,
                wind_boost: Vec2::new(0.6, 0.3),
                fog_boost: 0.0006,
                cloud_coverage_override: Some(0.82),
                ..base
            },
            WeatherPreset::LightRain => Self {
                rain_intensity: 0.38,
                wetness: 0.62,
                puddle_level: 0.28,
                wind_boost: Vec2::new(1.0, 0.5),
                fog_boost: 0.0014,
                cloud_coverage_override: Some(0.74),
                ..base
            },
            WeatherPreset::HeavyRain => Self {
                rain_intensity: 0.82,
                wetness: 0.92,
                puddle_level: 0.68,
                wind_boost: Vec2::new(1.9, 0.9),
                fog_boost: 0.0026,
                cloud_coverage_override: Some(0.89),
                ..base
            },
            WeatherPreset::Thunderstorm => Self {
                rain_intensity: 1.0,
                wetness: 1.0,
                puddle_level: 0.92,
                wind_boost: Vec2::new(3.6, 1.6),
                fog_boost: 0.0034,
                cloud_coverage_override: Some(0.96),
                ..base
            },
            WeatherPreset::LightSnow => Self {
                snow_intensity: 0.42,
                snow_cover: 0.62,
                wind_boost: Vec2::new(1.1, 0.5),
                fog_boost: 0.0018,
                cloud_coverage_override: Some(0.82),
                ..base
            },
            WeatherPreset::Blizzard => Self {
                snow_intensity: 1.0,
                snow_cover: 1.0,
                wind_boost: Vec2::new(5.2, 2.4),
                fog_boost: 0.0050,
                cloud_coverage_override: Some(0.96),
                ..base
            },
            WeatherPreset::DustStorm => Self {
                wind_boost: Vec2::new(6.5, 2.2),
                fog_boost: 0.0080,
                cloud_coverage_override: Some(0.55),
                ..base
            },
        }
    }

    /// Ergonomic builder for gameplay code (W6-8/W7-1A): clamp the five continuous intensities/wetness/
    /// puddles/snow-cover parameters to `0..1`; storm wind, fog boost, cloud override and lightning default
    /// off. Chain [`WeatherState::with_storm`] to set the storm fields.
    pub fn from_params(rain_intensity: f32, snow_intensity: f32, wetness: f32, puddle_level: f32, snow_cover: f32) -> Self {
        let c = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Self { rain_intensity: c(rain_intensity), snow_intensity: c(snow_intensity), wetness: c(wetness), puddle_level: c(puddle_level), snow_cover: c(snow_cover), ..Self::preset(WeatherPreset::Clear) }
    }

    /// Set the storm-side parameters (wind boost, fog boost, cloud coverage override) in one call.
    pub fn with_storm(mut self, wind_boost: Vec2, fog_boost: f32, cloud_coverage_override: Option<f32>) -> Self {
        self.wind_boost = if wind_boost.is_finite() { wind_boost } else { Vec2::ZERO };
        self.fog_boost = if fog_boost.is_finite() { fog_boost.max(0.0) } else { 0.0 };
        self.cloud_coverage_override = cloud_coverage_override.filter(|c| c.is_finite()).map(|c| c.clamp(0.0, 1.0));
        self
    }

    /// True when the GPU precipitation pass has anything to draw.
    pub fn has_precipitation(&self) -> bool {
        self.rain_intensity > 0.001 || self.snow_intensity > 0.001
    }

    /// Advance this state smoothly towards `target` by `dt` seconds. Deterministic for a given `seed`.
    ///
    /// Time constants match the design brief: falling rain/snow changes in ~2 s, rain wets porous surfaces
    /// in ~15 s, surfaces dry in ~45 s, puddles fill in ~12 s and drain gradually after wetness drops, snow
    /// accumulates over ~30 s and melts over ~60 s, and thunderstorms emit deterministic lightning pulses.
    pub fn advance(&mut self, target: &WeatherState, dt: f32, seed: u32) {
        let dt = if dt.is_finite() && dt > 0.0 { dt.min(0.25) } else { 0.0 };
        if dt > 0.0 {
            // Precipitation rates respond quickly to weather changes.
            self.rain_intensity = approach_exp(self.rain_intensity, target.rain_intensity, 2.0, dt);
            self.snow_intensity = approach_exp(self.snow_intensity, target.snow_intensity, 2.0, dt);
            self.wind_boost = self.wind_boost.lerp(target.wind_boost, 1.0 - (-dt / 3.0).exp());
            self.fog_boost = approach_exp(self.fog_boost, target.fog_boost, 3.0, dt);

            // Wetness: rain wets in ~15 s, drying takes ~45 s (linear rate so the timing is obvious).
            if target.wetness > self.wetness {
                self.wetness = (self.wetness + dt / 15.0 * (0.35 + 0.65 * self.rain_intensity)).min(target.wetness);
            } else if target.wetness < self.wetness {
                self.wetness = (self.wetness - dt / 45.0 * (1.0 - 0.55 * self.rain_intensity)).max(target.wetness);
            }
            self.wetness = self.wetness.clamp(0.0, 1.0);

            // Puddles fill while it rains (and surfaces are wet) and drain once wetness recedes.
            if target.puddle_level > self.puddle_level {
                let fill = dt / 12.0 * (0.25 + 0.75 * self.rain_intensity.max(self.wetness * 0.5));
                self.puddle_level = (self.puddle_level + fill).min(target.puddle_level);
            } else if target.puddle_level < self.puddle_level {
                let dry = (1.0 - self.wetness).clamp(0.05, 1.0);
                let drain = dt / 65.0 * (0.2 + 0.8 * dry);
                self.puddle_level = (self.puddle_level - drain).max(target.puddle_level);
            }
            self.puddle_level = self.puddle_level.clamp(0.0, 1.0);

            // Snow accumulation (~30 s) and melt (~60 s).
            if target.snow_cover > self.snow_cover {
                let rate = dt / 30.0 * (0.55 + 0.45 * self.snow_intensity);
                self.snow_cover = (self.snow_cover + rate).min(target.snow_cover);
            } else if target.snow_cover < self.snow_cover {
                let melt_warmth = 0.55 + 0.45 * self.wetness;
                self.snow_cover = (self.snow_cover - dt / 40.0 * melt_warmth).max(target.snow_cover);
            }
            self.snow_cover = self.snow_cover.clamp(0.0, 1.0);

            // Cloud coverage override eases towards the target.
            self.cloud_coverage_override = match (self.cloud_coverage_override, target.cloud_coverage_override) {
                (Some(a), Some(b)) => {
                    let v = approach_exp(a, b, 3.0, dt);
                    Some(v.clamp(0.0, 1.0))
                }
                (Some(a), None) => {
                    let v = a * (-dt / 3.0).exp();
                    if v > 0.01 {
                        Some(v)
                    } else {
                        None
                    }
                }
                (None, Some(b)) => {
                    let v = b * (1.0 - (-dt / 3.0).exp());
                    if v > 0.01 {
                        Some(v)
                    } else {
                        None
                    }
                }
                (None, None) => None,
            };

            self.lightning_clock = (self.lightning_clock + dt).max(0.0);
        }

        // Deterministic occasional storm pulses; manual `target.lightning_flash` also works as an override.
        let storm = target.rain_intensity > 0.9
            && target.wind_boost.x > 2.4
            && target.snow_intensity < 0.05
            && target.cloud_coverage_override.unwrap_or(0.0) > 0.9;
        let pulse = if storm { lightning_pulse(self.lightning_clock, seed) } else { 0.0 };
        let target_flash = target.lightning_flash.clamp(0.0, 1.0);
        let wanted = pulse.max(target_flash);
        if wanted > self.lightning_flash {
            self.lightning_flash = wanted;
        } else {
            let decay = (-dt / 0.085).exp();
            self.lightning_flash = (self.lightning_flash * decay).max(wanted * 0.98);
        }
        self.lightning_flash = self.lightning_flash.clamp(0.0, 1.0);
    }
}

fn approach_exp(cur: f32, target: f32, tau: f32, dt: f32) -> f32 {
    if tau <= 0.0 {
        return target;
    }
    let k = 1.0 - (-dt / tau).exp();
    cur + (target - cur) * k
}

fn hash01(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / 16_777_216.0
}

/// Deterministic double-stroke lightning pulse schedule: a flash roughly every 4.5-6.0 seconds with a
/// short bright leader and a decaying afterglow.
fn lightning_pulse(clock: f32, seed: u32) -> f32 {
    if !clock.is_finite() || clock < 0.0 {
        return 0.0;
    }
    let period = 5.2f32;
    let slot = (clock / period).floor() as i64;
    let mut best = 0.0f32;
    for d in 0..=1i64 {
        let k = slot - d;
        if k < 0 {
            continue;
        }
        let ku = k as u32;
        let h0 = hash01(ku, seed ^ 0xA511_E9B3);
        let h1 = hash01(ku, seed ^ 0x3C6E_F372);
        let start = k as f32 * period + 0.25 + h0 * 1.6;
        let amp = 0.62 + 0.38 * h1;
        let t = clock - start;
        if t < 0.0 || t > 1.2 {
            continue;
        }
        // Main stroke + secondary flicker stroke ~90 ms later, both exponential decay.
        let main = (-t / 0.075).exp();
        let t2 = t - 0.085 - 0.03 * h1;
        let sub = if t2 > 0.0 { 0.55 * (-t2 / 0.11).exp() } else { 0.0 };
        let fade_tail = 1.0 - smoothstep(0.65, 1.2, t);
        let v = amp * (main + sub).min(1.25) * fade_tail;
        best = best.max(v);
    }
    best.clamp(0.0, 1.0)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < 1e-6 {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One ground deformation stamp: a soft radial depression with a raised displaced rim, optionally elongated
/// along `dir_xz` (vehicle direction / footprint orientation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundTrackStamp {
    /// Centre on the XZ plane, in render space (the same space as `RenderFrame::camera`).
    pub pos_xz: Vec2,
    /// Influence radius in metres (e.g. 0.08-0.10 for a footstep, 0.15-0.22 for a wheel rut).
    pub radius: f32,
    /// Depression depth in metres (positive sinks the ground, e.g. 0.05-0.18).
    pub depth: f32,
    /// Raised displaced rim/shoulder height in metres (e.g. 0.02-0.06).
    pub rim_height: f32,
    /// Optional travel direction on XZ (zero = round stamp). Non-zero gently elongates the footprint along it.
    pub dir_xz: Vec2,
}

impl Default for GroundTrackStamp {
    fn default() -> Self {
        Self { pos_xz: Vec2::ZERO, radius: 0.1, depth: 0.05, rim_height: 0.02, dir_xz: Vec2::ZERO }
    }
}

impl GroundTrackStamp {
    pub fn new(pos_xz: Vec2, radius: f32, depth: f32, rim_height: f32, dir_xz: Vec2) -> Self {
        Self { pos_xz, radius, depth, rim_height, dir_xz }
    }

    /// Clamp to sane finite ranges so a bad game value cannot corrupt the GPU buffer.
    pub fn sanitized(self) -> Option<Self> {
        if !self.pos_xz.is_finite() || !self.dir_xz.is_finite() {
            return None;
        }
        let radius = if self.radius.is_finite() { self.radius.clamp(0.01, 6.0) } else { return None };
        let depth = if self.depth.is_finite() { self.depth.clamp(0.0, 0.35) } else { return None };
        let rim_height = if self.rim_height.is_finite() { self.rim_height.clamp(0.0, 0.15) } else { return None };
        Some(Self { pos_xz: self.pos_xz, radius, depth, rim_height, dir_xz: self.dir_xz })
    }
}

/// True when world point `p` is inside any of the shelter boxes (used by CPU-side helpers/tests).
pub fn shelter_contains(boxes: &[Aabb], p: Vec3) -> bool {
    boxes.iter().take(16).any(|b| b.is_valid() && b.contains_point(p))
}

/// The renderer honours at most this many shelter exclusion boxes.
pub const MAX_SHELTER_BOXES: usize = 16;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_cover_all_weather_regimes() {
        assert_eq!(WeatherPreset::Clear, WeatherPreset::Clear);
        let clear = WeatherState::preset(WeatherPreset::Clear);
        assert_eq!(clear, WeatherState::default());
        assert_eq!(clear.rain_intensity, 0.0);
        assert!(clear.cloud_coverage_override.is_none());
        let heavy = WeatherState::preset(WeatherPreset::HeavyRain);
        assert!(heavy.rain_intensity > 0.7 && heavy.wetness > 0.8 && heavy.puddle_level > 0.5);
        let storm = WeatherState::preset(WeatherPreset::Thunderstorm);
        assert!(storm.rain_intensity >= 0.99 && storm.cloud_coverage_override.unwrap_or(0.0) > 0.9);
        let blizzard = WeatherState::preset(WeatherPreset::Blizzard);
        assert!(blizzard.snow_intensity >= 0.99 && blizzard.snow_cover > 0.95);
        for p in [WeatherPreset::Overcast, WeatherPreset::LightRain, WeatherPreset::LightSnow, WeatherPreset::DustStorm] {
            let s = WeatherState::preset(p);
            assert!(s.rain_intensity.is_finite() && s.snow_intensity.is_finite() && s.wetness.is_finite());
            assert!(s.wetness >= 0.0 && s.wetness <= 1.0 && s.puddle_level >= 0.0 && s.puddle_level <= 1.0);
            assert!(s.snow_cover >= 0.0 && s.snow_cover <= 1.0);
            assert!(s.rain_intensity >= 0.0 && s.snow_intensity >= 0.0);
        }
    }

    #[test]
    fn advance_wets_faster_than_it_dries_and_drains_puddles() {
        let rain = WeatherState::preset(WeatherPreset::HeavyRain);
        let mut s = WeatherState::default();
        // One second of rain raises wetness measurably; 15 s reaches the rain target.
        for _ in 0..60 {
            s.advance(&rain, 1.0 / 60.0, 7);
        }
        assert!(s.wetness > 0.03 && s.wetness < 0.6, "1s wetness {}", s.wetness);
        assert!(s.rain_intensity > 0.25, "1s rain intensity {}", s.rain_intensity);
        for _ in 0..15 * 60 {
            s.advance(&rain, 1.0 / 60.0, 7);
        }
        assert!(s.wetness > 0.85, "15s wetness {}", s.wetness);
        assert!(s.puddle_level > 0.4, "puddles should fill while raining: {}", s.puddle_level);
        // Now clear weather: wetness dries slowly (~45 s) and puddles drain after wetness drops.
        let clear = WeatherState::default();
        let wet_before = s.wetness;
        for _ in 0..10 * 60 {
            s.advance(&clear, 1.0 / 60.0, 7);
        }
        let dropped_10s = wet_before - s.wetness;
        assert!(dropped_10s > 0.1 && dropped_10s < 0.45, "10s dry drop {dropped_10s}");
        for _ in 0..80 * 60 {
            s.advance(&clear, 1.0 / 60.0, 7);
        }
        assert!(s.wetness < 0.05, "wetness should dry out: {}", s.wetness);
        assert!(s.puddle_level < 0.15, "puddles should drain: {}", s.puddle_level);
        assert!(s.rain_intensity < 0.01);
    }

    #[test]
    fn snow_accumulates_and_melts_smoothly() {
        let blizzard = WeatherState::preset(WeatherPreset::Blizzard);
        let mut s = WeatherState::default();
        for _ in 0..30 * 60 {
            s.advance(&blizzard, 1.0 / 60.0, 11);
        }
        assert!(s.snow_cover > 0.8, "30s snow cover {}", s.snow_cover);
        let clear = WeatherState::default();
        for _ in 0..60 * 60 {
            s.advance(&clear, 1.0 / 60.0, 11);
        }
        assert!(s.snow_cover < 0.25, "60s snow melt {}", s.snow_cover);
    }

    #[test]
    fn thunderstorm_lightning_is_deterministic_and_pulses() {
        let storm = WeatherState::preset(WeatherPreset::Thunderstorm);
        let mut a = WeatherState::default();
        let mut b = WeatherState::default();
        let mut peak_a = 0.0f32;
        let mut saw_pulse = false;
        for _ in 0..15 * 120 {
            a.advance(&storm, 1.0 / 120.0, 0xC0FFEE);
            b.advance(&storm, 1.0 / 120.0, 0xC0FFEE);
            assert_eq!(a, b, "lightning advance must be deterministic");
            peak_a = peak_a.max(a.lightning_flash);
            if a.lightning_flash > 0.3 {
                saw_pulse = true;
            }
        }
        assert!(saw_pulse && peak_a > 0.5, "no lightning pulse in 15 s: peak {peak_a}");
        let clear = WeatherState::preset(WeatherPreset::Clear);
        let mut c = WeatherState::default();
        for _ in 0..5 * 120 {
            c.advance(&clear, 1.0 / 120.0, 1);
        }
        assert_eq!(c.lightning_flash, 0.0, "clear weather must not flash");
    }

    #[test]
    fn stamp_sanitization_and_shelter_containment() {
        let s = GroundTrackStamp::new(Vec2::new(1.0, 2.0), -1.0, 10.0, 10.0, Vec2::new(1.0, 0.0)).sanitized().unwrap();
        assert!(s.radius >= 0.01 && s.depth <= 0.35 && s.rim_height <= 0.15);
        assert!(GroundTrackStamp { pos_xz: Vec2::new(f32::NAN, 0.0), ..Default::default() }.sanitized().is_none());
        let boxes = [Aabb::new(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0))];
        assert!(shelter_contains(&boxes, Vec3::new(0.0, 1.0, 0.0)));
        assert!(!shelter_contains(&boxes, Vec3::new(2.0, 1.0, 0.0)));
    }
}
