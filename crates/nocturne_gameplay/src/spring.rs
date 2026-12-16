//! Closed-form damped springs: exact for a constant target over a step, so they cannot blow up at stiff settings and
//! give identical results whether stepped once at 1/30 s or twice at 1/60 s. Every procedural motion runs on these:
//! viewmodel sway, kick, landing dip, camera roll, FOV, pivot following and camera shake impulses.
//!
//! Guides / references: `docs/references/gameplay-ai-feel-level.md` Brief 3.2 (Holden's halflife form for critical
//! damping, Juckett's coefficients for the under- and over-damped regimes). No Blueprint Bin guide covers springs.

use glam::Vec3;

/// Exact step of `x'' = -w^2 (x - goal) - 2 z w x'` over `dt`. `omega` in rad/s, `zeta` the damping ratio
/// (1 = critical, < 1 overshoots, > 1 is sluggish). Returns the new `(x, v)`.
pub fn step(x: f32, v: f32, goal: f32, omega: f32, zeta: f32, dt: f32) -> (f32, f32) {
    if dt <= 0.0 || omega <= 1e-6 {
        return (x, v);
    }
    let x0 = x - goal;
    let (nx, nv) = if (zeta - 1.0).abs() < 1e-4 {
        let e = (-omega * dt).exp();
        let j1 = v + omega * x0;
        (e * (x0 + j1 * dt), e * (v - omega * j1 * dt))
    } else if zeta < 1.0 {
        let alpha = omega * (1.0 - zeta * zeta).sqrt();
        let e = (-omega * zeta * dt).exp();
        let (s, c) = (alpha * dt).sin_cos();
        let k = omega * zeta / alpha;
        (e * (x0 * (c + k * s) + v * s / alpha), e * (v * (c - k * s) - x0 * (omega * omega / alpha) * s))
    } else {
        let root = (zeta * zeta - 1.0).sqrt();
        let r1 = -omega * (zeta - root);
        let r2 = -omega * (zeta + root);
        let c2 = (v - r1 * x0) / (r2 - r1);
        let c1 = x0 - c2;
        let (e1, e2) = ((r1 * dt).exp(), (r2 * dt).exp());
        (c1 * e1 + c2 * e2, r1 * c1 * e1 + r2 * c2 * e2)
    };
    (nx + goal, nv)
}

/// Critical-damping angular frequency from a halflife in seconds (Holden: `omega = 2 ln2 / h`).
pub fn omega_from_halflife(h: f32) -> f32 {
    2.0 * std::f32::consts::LN_2 / h.max(1e-4)
}

/// One scalar spring.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    pub fn new(x: f32) -> Self {
        Self { x, v: 0.0 }
    }
    pub fn update(&mut self, goal: f32, omega: f32, zeta: f32, dt: f32) {
        let (x, v) = step(self.x, self.v, goal, omega, zeta, dt);
        self.x = x;
        self.v = v;
    }
    /// Critically damped toward `goal` with a halflife.
    pub fn update_h(&mut self, goal: f32, halflife: f32, dt: f32) {
        self.update(goal, omega_from_halflife(halflife), 1.0, dt)
    }
    /// Add an instantaneous velocity (impulse).
    pub fn kick(&mut self, dv: f32) {
        self.v += dv;
    }
}

/// Three independent springs sharing parameters (position offsets).
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring3 {
    pub x: Vec3,
    pub v: Vec3,
}

impl Spring3 {
    pub fn update(&mut self, goal: Vec3, omega: f32, zeta: f32, dt: f32) {
        for k in 0..3 {
            let (x, v) = step(self.x[k], self.v[k], goal[k], omega, zeta, dt);
            self.x[k] = x;
            self.v[k] = v;
        }
    }
    pub fn update_h(&mut self, goal: Vec3, halflife: f32, dt: f32) {
        self.update(goal, omega_from_halflife(halflife), 1.0, dt)
    }
    pub fn kick(&mut self, dv: Vec3) {
        self.v += dv;
    }
}

/// Smoothstep-style easing used for keyed poses.
pub fn smootherstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_size_independent_all_regimes() {
        for zeta in [0.45f32, 1.0, 1.7] {
            let (mut a, mut b) = ((0.3f32, 1.2f32), (0.3f32, 1.2f32));
            a = step(a.0, a.1, 0.1, 14.0, zeta, 1.0 / 30.0);
            for _ in 0..2 {
                b = step(b.0, b.1, 0.1, 14.0, zeta, 1.0 / 60.0);
            }
            assert!((a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-4, "zeta {zeta}: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn converges_and_critical_does_not_overshoot() {
        let mut s = Spring::new(1.0);
        let mut min = 1.0f32;
        for _ in 0..600 {
            s.update_h(0.0, 0.1, 1.0 / 60.0);
            min = min.min(s.x);
        }
        assert!(s.x.abs() < 1e-4 && min >= -1e-4, "x {} min {min}", s.x);
    }

    #[test]
    fn under_damped_overshoots() {
        let mut s = Spring::new(1.0);
        let mut min = 1.0f32;
        for _ in 0..120 {
            s.update(0.0, 22.0, 0.45, 1.0 / 60.0);
            min = min.min(s.x);
        }
        assert!(min < -0.05, "expected overshoot, min {min}");
    }

    #[test]
    fn halflife_halves_error_quickly() {
        let mut s = Spring::new(1.0);
        let h = 0.1;
        // Critical damping has a (1 + w t) factor on the decay, so the error is under 0.6 after one halflife and under 0.25 after two.
        for _ in 0..6 {
            s.update_h(0.0, h, 1.0 / 60.0);
        }
        assert!(s.x < 0.6, "after one halflife: {}", s.x);
        for _ in 0..6 {
            s.update_h(0.0, h, 1.0 / 60.0);
        }
        assert!(s.x < 0.25, "after two halflives: {}", s.x);
    }

    #[test]
    fn stable_with_huge_dt_and_zero_dt() {
        let mut s = Spring { x: 1.0, v: 5.0 };
        s.update(0.0, 400.0, 0.3, 5.0);
        assert!(s.x.is_finite() && s.v.is_finite());
        let before = s;
        s.update(0.0, 20.0, 1.0, 0.0);
        assert_eq!((s.x, s.v), (before.x, before.v));
    }
}
