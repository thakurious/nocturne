//! Shared time-varying aerodynamic wind field.

use glam::Vec3;

/// Deterministic spatial-temporal wind used by both the XPBD and NeDO solvers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindField {
    pub base: Vec3,
    pub gust: f32,
    pub freq: f32,
    pub swirl: f32,
    pub phase: f32,
}

impl Default for WindField {
    fn default() -> Self {
        Self::steady(Vec3::new(0.6, 0.15, -4.2))
    }
}

impl WindField {
    pub fn new(base: Vec3, gust: f32, freq: f32, swirl: f32, phase: f32) -> Self {
        Self { base, gust, freq, swirl, phase }
    }

    pub fn steady(base: Vec3) -> Self {
        Self { base, gust: 0.0, freq: 1.0, swirl: 0.0, phase: 0.0 }
    }

    /// Sample the wind velocity at world position `p` and time `t` (seconds).
    #[inline]
    pub fn sample(&self, p: Vec3, t: f32) -> Vec3 {
        let g1 = (self.freq * t + self.phase).sin();
        let g2 = (self.freq * 2.17 * t + 1.7 + self.phase * 0.7).sin();
        let gust = 1.0 + self.gust * (0.62 * g1 + 0.38 * g2);
        let sw = self.swirl * (1.0 + 0.5 * g2);
        let side = (self.freq * 1.31 * t + p.x * 1.3 + p.y * 0.9 + p.z * 0.7 + self.phase).sin();
        let lift = (self.freq * 1.73 * t + p.x * 0.8 + p.z * 1.1 + 2.1).cos();
        self.base * gust + Vec3::new(sw * side * 0.4, sw * lift * 0.35, sw * side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_wind_is_constant() {
        let w = WindField::steady(Vec3::new(1.0, 2.0, -3.0));
        for t in [0.0, 0.37, 12.5] {
            assert_eq!(w.sample(Vec3::new(4.0, -2.0, 7.0), t), Vec3::new(1.0, 2.0, -3.0));
        }
    }

    #[test]
    fn gusting_wind_is_deterministic_and_bounded() {
        let w = WindField::new(Vec3::new(0.5, 0.1, -4.0), 0.5, 1.4, 1.2, 0.3);
        let a = w.sample(Vec3::new(0.2, 1.3, -0.4), 2.25);
        let b = w.sample(Vec3::new(0.2, 1.3, -0.4), 2.25);
        assert_eq!(a, b);
        assert!(a.length() < 12.0);
        assert!(a.is_finite());
    }
}
