//! Fixed-timestep accumulator ("fixed update, variable render") with interpolation alpha.
//!
//! Guides: `fixed-timestep-loop--bevyengine-bevy` (integer-duration accumulator, drain loop, alpha = R/H,
//! no catch-up cap in the reference so we add one) and `bounded-frame-loop--xikhar-papertrails`
//! (clamp huge deltas so a stall cannot teleport the simulation).
//!
//! Nothing here reads a wall clock: the caller feeds the real frame delta (windowed play) or uses
//! [`FixedStep::manual`] (captures, benchmarks, tests) where every frame advances exactly N ticks.
//! Time is held in integer nanoseconds so tick counts never drift with float rounding.

use crate::SIM_HZ;

/// Result of feeding one frame delta to [`FixedStep::advance`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepResult {
    /// How many fixed ticks to run this frame (call the sim `ticks` times with `dt`).
    pub ticks: u32,
    /// Render interpolation factor in [0,1): `render = lerp(prev_state, curr_state, alpha)`.
    pub alpha: f32,
    /// Seconds of real time discarded this frame (delta clamp and/or catch-up cap). 0 in steady state.
    pub dropped_s: f64,
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    /// Real-time: delta supplied by the caller.
    Realtime,
    /// Deterministic: every `advance` runs exactly this many ticks, ignoring the delta.
    Manual(u32),
}

#[derive(Clone, Debug)]
pub struct FixedStep {
    step_ns: u64,
    accum_ns: u64,
    max_delta_ns: u64,
    max_ticks: u32,
    mode: Mode,
    tick_count: u64,
}

impl FixedStep {
    /// 60 Hz stepper (`SIM_HZ`) with a 100 ms delta clamp and at most 6 catch-up ticks per frame.
    pub fn new() -> Self {
        Self::with_hz(SIM_HZ as f64)
    }

    pub fn with_hz(hz: f64) -> Self {
        assert!(hz.is_finite() && hz > 0.0, "FixedStep hz must be positive and finite");
        let step_ns = ((1.0e9 / hz).round() as u64).max(1);
        Self { step_ns, accum_ns: 0, max_delta_ns: 100_000_000, max_ticks: 6, mode: Mode::Realtime, tick_count: 0 }
    }

    /// Deterministic mode: each `advance` runs exactly `ticks_per_frame` ticks and alpha is 1 (render the newest state).
    pub fn manual(ticks_per_frame: u32) -> Self {
        let mut s = Self::new();
        s.mode = Mode::Manual(ticks_per_frame);
        s
    }

    /// Clamp any single frame delta to `max_delta_s` (tab stall, breakpoint) and run at most `max_ticks` per frame.
    pub fn with_limits(mut self, max_delta_s: f64, max_ticks: u32) -> Self {
        self.max_delta_ns = (max_delta_s.max(0.0) * 1.0e9) as u64;
        self.max_ticks = max_ticks.max(1);
        self
    }

    /// Seconds per tick.
    pub fn dt(&self) -> f32 {
        self.step_ns as f32 * 1.0e-9
    }
    pub fn dt_f64(&self) -> f64 {
        self.step_ns as f64 * 1.0e-9
    }
    /// Total ticks issued so far.
    pub fn tick_count(&self) -> u64 {
        self.tick_count
    }
    /// Simulated seconds so far (`tick_count * dt`); the authoritative clock for anything that must be reproducible.
    pub fn sim_time(&self) -> f64 {
        self.tick_count as f64 * self.dt_f64()
    }
    pub fn is_manual(&self) -> bool {
        matches!(self.mode, Mode::Manual(_))
    }

    /// Feed the real frame delta in seconds. Non-finite or negative deltas count as zero.
    pub fn advance(&mut self, real_dt_s: f64) -> StepResult {
        match self.mode {
            Mode::Manual(n) => {
                self.tick_count += n as u64;
                StepResult { ticks: n, alpha: 1.0, dropped_s: 0.0 }
            }
            Mode::Realtime => {
                let d = if real_dt_s.is_finite() && real_dt_s > 0.0 { (real_dt_s * 1.0e9) as u64 } else { 0 };
                let mut dropped = 0u64;
                let clamped = d.min(self.max_delta_ns);
                dropped += d - clamped;
                self.accum_ns += clamped;
                let mut ticks = (self.accum_ns / self.step_ns) as u32;
                self.accum_ns %= self.step_ns;
                if ticks > self.max_ticks {
                    dropped += (ticks - self.max_ticks) as u64 * self.step_ns;
                    ticks = self.max_ticks;
                }
                self.tick_count += ticks as u64;
                StepResult {
                    ticks,
                    alpha: (self.accum_ns as f64 / self.step_ns as f64) as f32,
                    dropped_s: dropped as f64 * 1.0e-9,
                }
            }
        }
    }

    /// Drop any banked time (after loading a level, un-pausing, etc).
    pub fn reset_accumulator(&mut self) {
        self.accum_ns = 0;
    }
}

impl Default for FixedStep {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bevy_worked_case() {
        // H = 15.625 ms (64 Hz): feed 10 ms -> 0 ticks; feed 25.15625 ms -> 2 ticks, fraction 0.25.
        let mut f = FixedStep::with_hz(64.0);
        let r = f.advance(0.010);
        assert_eq!(r.ticks, 0);
        let r = f.advance(0.02515625);
        assert_eq!(r.ticks, 2);
        assert!((r.alpha - 0.25).abs() < 1e-5, "alpha {}", r.alpha);
        assert_eq!(f.tick_count(), 2);
    }

    #[test]
    fn exact_delta_equals_one_tick() {
        let mut f = FixedStep::new();
        let dt = f.dt_f64();
        let r = f.advance(dt);
        assert_eq!(r.ticks, 1);
        assert!(r.alpha < 1e-6);
        assert_eq!(f.advance(0.0).ticks, 0);
    }

    #[test]
    fn steady_60hz_never_drifts() {
        let mut f = FixedStep::new();
        let mut total = 0u64;
        for _ in 0..6000 {
            total += f.advance(1.0 / 60.0).ticks as u64;
        }
        assert!((5999..=6000).contains(&total), "total {total}");
    }

    #[test]
    fn huge_delta_is_clamped_and_capped() {
        let mut f = FixedStep::new().with_limits(0.25, 4);
        let r = f.advance(10.0);
        assert_eq!(r.ticks, 4);
        assert!(r.dropped_s > 9.7);
        // After a stall the accumulator holds < 1 tick: next normal frame is normal.
        let r = f.advance(1.0 / 60.0);
        assert!(r.ticks <= 1);
    }

    #[test]
    fn bad_deltas_are_zero() {
        let mut f = FixedStep::new();
        assert_eq!(f.advance(f64::NAN).ticks, 0);
        assert_eq!(f.advance(-1.0).ticks, 0);
        assert_eq!(f.advance(f64::INFINITY).ticks, 0);
    }

    #[test]
    fn manual_mode_ignores_delta() {
        let mut f = FixedStep::manual(2);
        for _ in 0..10 {
            let r = f.advance(123.0);
            assert_eq!((r.ticks, r.alpha), (2, 1.0));
        }
        assert_eq!(f.tick_count(), 20);
        assert!((f.sim_time() - 20.0 / 60.0).abs() < 1e-6);
    }

    #[test]
    fn alpha_is_in_unit_range() {
        let mut f = FixedStep::new();
        for i in 0..1000 {
            let r = f.advance(0.001 * (1 + i % 40) as f64);
            assert!((0.0..1.0).contains(&r.alpha));
        }
    }
}
